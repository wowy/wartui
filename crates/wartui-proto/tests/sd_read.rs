//! The SD log's reader, driven step by step on an in-memory card and checked against `fatfs`, a
//! FAT32 implementation written by someone else, and against the log's own writer running beside
//! it.

use std::io::{Read, Write};

use wartui_proto::link::{SD_FILES_MAX, SD_READ_MAX, SdFile};
use wartui_proto::sd::BLOCK;
use wartui_proto::sd::append::{Appender, Policy, SCAN_MAX};
use wartui_proto::sd::fat::{self, DirEntry, EOC, attr, dir_entry, is_link, sector_of, set_entry};
use wartui_proto::sd::format::plan;
use wartui_proto::sd::inspect::{Volume, volume};
use wartui_proto::sd::read::{Missing, Reader, Step};

#[path = "common/sd_card.rs"]
mod sd_card;
use sd_card::{Card, Driver};

/// A seeded xorshift, so every random test is reproducible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }

    fn block(&mut self) -> [u8; BLOCK] {
        let mut block = [0; BLOCK];
        for chunk in block.chunks_mut(8) {
            chunk.copy_from_slice(&self.next().to_le_bytes());
        }
        block
    }
}

/// A volume `fatfs` formatted, with no partition table: `sectors` long, clusters of
/// `cluster_bytes`.
fn by_fatfs(sectors: u32, cluster_bytes: u32) -> (Card, Volume) {
    let mut card = Card::new(u64::from(sectors));
    let options = fatfs::FormatVolumeOptions::new()
        .fat_type(fatfs::FatType::Fat32)
        .bytes_per_cluster(cluster_bytes)
        .total_sectors(sectors);
    fatfs::format_volume(card.partition(0), options).expect("formats");
    let found = volume(&card.block(0), 0).expect("a FAT32 volume");
    (card, found)
}

/// The smallest FAT32 volume `fatfs` makes: 512-byte clusters, so a chain crosses FAT sectors
/// often.
fn small() -> (Card, Volume) {
    by_fatfs(70_000, 512)
}

/// Make `dirs`, then write `files`, with `fatfs`.
fn create(card: &mut Card, found: &Volume, dirs: &[&str], files: &[(&str, &[u8])]) {
    let fs = fatfs::FileSystem::new(card.partition(found.start), fatfs::FsOptions::new())
        .expect("mounts");
    let root = fs.root_dir();
    for dir in dirs {
        root.create_dir(dir).expect("creates the directory");
    }
    for (path, bytes) in files {
        root.create_file(path).expect("creates").write_all(bytes).expect("writes");
    }
    drop(root);
    fs.unmount().expect("unmounts");
}

/// Write `files` into `LOG/` with `fatfs`, a `chunk` of each in turn, so their chains interleave.
fn interleaved(card: &mut Card, found: &Volume, files: &[(&str, &[u8])], chunk: usize) {
    let fs = fatfs::FileSystem::new(card.partition(found.start), fatfs::FsOptions::new())
        .expect("mounts");
    let root = fs.root_dir();
    root.create_dir("LOG").expect("creates LOG");
    let mut open: Vec<_> =
        files.iter().map(|(path, _)| root.create_file(path).expect("creates")).collect();
    let longest = files.iter().map(|(_, bytes)| bytes.len()).max().unwrap_or(0);
    for at in (0..longest).step_by(chunk) {
        for (file, (_, bytes)) in open.iter_mut().zip(files) {
            if at < bytes.len() {
                file.write_all(&bytes[at..(at + chunk).min(bytes.len())]).expect("writes");
            }
        }
    }
    drop(open);
    drop(root);
    fs.unmount().expect("unmounts");
}

/// A file's bytes, as `fatfs` reads them.
fn fatfs_read(card: &Card, found: &Volume, path: &str) -> Vec<u8> {
    let mut copy = card.clone();
    let fs = fatfs::FileSystem::new(copy.partition(found.start), fatfs::FsOptions::new())
        .expect("mounts");
    let mut out = Vec::new();
    fs.root_dir().open_file(path).expect("opens").read_to_end(&mut out).expect("reads");
    out
}

/// The log files `fatfs` lists in `LOG/`, in its order.
fn fatfs_list(card: &Card, found: &Volume) -> Vec<SdFile> {
    let mut copy = card.clone();
    let fs = fatfs::FileSystem::new(copy.partition(found.start), fatfs::FsOptions::new())
        .expect("mounts");
    let dir = fs.root_dir().open_dir("LOG").expect("opens LOG");
    dir.iter()
        .map(|e| e.expect("reads"))
        .filter(fatfs::DirEntry::is_file)
        .filter_map(|e| {
            let name = e.short_file_name();
            let (stem, ext) = name.split_once('.')?;
            let number =
                (ext == "BIN" && stem.len() == 8 && stem.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| stem.parse().ok())??;
            Some(SdFile { number, size: u32::try_from(e.len()).expect("fits") })
        })
        .collect()
}

fn lba(found: &Volume, cluster: u32) -> u32 {
    found.cluster_lba(cluster).expect("a cluster of the data area")
}

/// FAT1's entry for `cluster`.
fn fat_entry(card: &Card, found: &Volume, cluster: u32) -> u32 {
    fat::entry(&card.block(u64::from(found.fat_start + sector_of(cluster))), cluster)
}

/// Set FAT entries in every copy.
fn set_fat(card: &mut Card, found: &Volume, entries: &[(u32, u32)]) {
    for copy in 0..u32::from(found.fats) {
        for &(cluster, value) in entries {
            let at = u64::from(found.fat_start + copy * found.fat_blocks + sector_of(cluster));
            let mut block = card.block(at);
            set_entry(&mut block, cluster, value);
            card.put(at, block);
        }
    }
}

/// The chain from `first` in FAT1.
fn chain_of(card: &Card, found: &Volume, first: u32) -> Vec<u32> {
    let mut out = vec![first];
    let mut at = first;
    loop {
        let next = fat_entry(card, found, at);
        if !is_link(next, found.clusters) {
            return out;
        }
        out.push(next);
        at = next;
    }
}

/// Log file `number`'s entry in `LOG/`.
fn log_entry(card: &Card, found: &Volume, number: u32) -> DirEntry {
    let root = card.block(u64::from(lba(found, found.root_cluster)));
    let log = (0..16).find_map(|i| dir_entry(&root, i).filter(|e| e.name == fat::LOG_DIR));
    for cluster in chain_of(card, found, log.expect("LOG").cluster) {
        for sector in 0..u32::from(found.sectors_per_cluster) {
            let block = card.block(u64::from(lba(found, cluster) + sector));
            let entries = (0..16).filter_map(|i| dir_entry(&block, i));
            let mut named = entries.filter(|e| !e.is_deleted() && !e.is_long_name());
            if let Some(entry) = named.find(|e| fat::parse_log_name(&e.name) == Some(number)) {
                return entry;
            }
        }
    }
    panic!("no file {number}");
}

fn mounted(found: &Volume) -> Reader {
    let mut reader = Reader::new();
    reader.mount(found);
    reader
}

/// The longest read from `offset`.
fn longest(offset: u32) -> u16 {
    SD_READ_MAX - (offset % BLOCK as u32) as u16
}

/// Pull file `number` whole, in the longest reads, as a host does.
fn pull(driver: &mut Driver, reader: &mut Reader, number: u32) -> Result<Vec<u8>, Missing> {
    let mut out = Vec::new();
    loop {
        let offset = u32::try_from(out.len()).expect("fits");
        match driver.read(reader, number, offset, longest(offset)) {
            Ok(bytes) => out.extend_from_slice(&bytes),
            Err(Missing::PastEnd) => return Ok(out),
            Err(missing) => return Err(missing),
        }
    }
}

/// A volume whose log the writer gave files 1 to 4, each 1,500 bytes of its number, with file 4
/// open.
fn four_files() -> (Driver, Appender, Volume) {
    let (card, found) = small();
    let mut app = Appender::new();
    app.mount(&found, Policy { file_max: 1500, keep_free_mb: 1 }).expect("mounts");
    let mut driver = Driver::new(card);
    driver.open(&mut app).expect("opens");
    for n in 1..=4u8 {
        driver.flush(&mut app, &[n; 1500]).expect("flushes");
        if n < 4 {
            driver.open(&mut app).expect("opens");
        }
    }
    (driver, app, found)
}

#[test]
fn reader_lists_every_log_file_with_its_size_when_log_holds_files() {
    let (mut card, found) = small();
    let files: [(&str, &[u8]); 4] = [
        ("LOG/00000001.BIN", &[1; 3000]),
        ("LOG/00000002.BIN", &[]),
        ("LOG/00000007.BIN", &[7; 70_000]),
        ("LOG/00000003.BIN", b"three"),
    ];
    create(&mut card, &found, &["LOG"], &files);
    let mut reader = mounted(&found);
    let mut driver = Driver::new(card);
    let listed = driver.list(&mut reader).expect("lists");
    let sizes = [(1, 3000), (2, 0), (7, 70_000), (3, 5)];
    let want: Vec<SdFile> = sizes.iter().map(|&(number, size)| SdFile { number, size }).collect();
    assert_eq!(listed, want, "in the order LOG/ holds them");
    assert_eq!(listed, fatfs_list(&driver.card, &found));
    assert!(driver.writes.is_empty(), "nothing written");
    // Again, from `LOG/`'s cluster kept: the root is not read.
    let root = lba(&found, found.root_cluster);
    assert_eq!(driver.list(&mut reader).expect("lists"), want);
    assert!(!driver.read_steps.contains(&Step::Read(root)), "{:?}", driver.read_steps);
}

#[test]
fn reader_lists_nothing_when_card_has_no_log_dir() {
    let (card, found) = small();
    let mut reader = mounted(&found);
    let mut driver = Driver::new(card);
    assert_eq!(driver.list(&mut reader), Ok(vec![]));
    assert_eq!(driver.read(&mut reader, 1, 0, 10), Err(Missing::NoFile));

    // A file named `LOG` holds no log either.
    let (mut card, found) = small();
    create(&mut card, &found, &[], &[("LOG", b"not a directory")]);
    let mut reader = mounted(&found);
    let mut driver = Driver::new(card);
    assert_eq!(driver.list(&mut reader), Ok(vec![]));
    assert_eq!(driver.read(&mut reader, 1, 0, 10), Err(Missing::NoFile));
}

#[test]
fn reader_skips_foreign_files_and_directories_when_listing() {
    let (mut card, found) = small();
    let files: [(&str, &[u8]); 6] = [
        ("LOG/00000003.BIN", b"three"),
        ("LOG/FOO.TXT", b"foo"),
        ("LOG/a long name for a file.txt", b"long"),
        ("LOG/12345678.TXT", b"not ours"),
        ("LOG/0000004.BIN", b"seven digits"),
        ("LOG/00000010.BIN", &[0xAB; 1500]),
    ];
    create(&mut card, &found, &["LOG", "LOG/00000005.BIN"], &files);
    let mut reader = mounted(&found);
    let mut driver = Driver::new(card);
    let listed = driver.list(&mut reader).expect("lists");
    let want = [SdFile { number: 3, size: 5 }, SdFile { number: 10, size: 1500 }];
    assert_eq!(listed, want);
    assert_eq!(driver.read(&mut reader, 5, 0, 10), Err(Missing::NoFile), "a directory");
    assert_eq!(driver.read(&mut reader, 10, 0, 2000), Ok(vec![0xAB; 1500]));
}

#[test]
fn reader_pages_listing_when_log_holds_more_than_a_page() {
    let (mut card, found) = small();
    let names: Vec<String> = (1..=150).map(|n| format!("LOG/{n:08}.BIN")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    create(&mut card, &found, &["LOG"], &files);
    let mut reader = mounted(&found);
    let mut driver = Driver::new(card);
    let listed = driver.list(&mut reader).expect("lists");
    assert!(driver.pages.len() >= 3, "{} pages", driver.pages.len());
    let paged = driver.read_steps.iter().filter(|s| **s == Step::Page).count();
    assert_eq!(paged, driver.pages.len() - 1, "the last page comes with Done");
    for page in &driver.pages {
        assert!(page.len() <= SD_FILES_MAX, "a page of {}", page.len());
    }
    let numbers: Vec<u32> = listed.iter().map(|f| f.number).collect();
    assert_eq!(numbers, (1..=150).collect::<Vec<u32>>());
    assert_eq!(listed, fatfs_list(&driver.card, &found));
}

#[test]
fn reader_reads_bytes_equal_to_fatfs_when_read_in_windows() {
    let volumes = [(70_000, 512, 700), (600_000, 4096, 5_000), (4_400_000, 32_768, 40_000)];
    for (sectors, cluster, chunk) in volumes {
        let (mut card, found) = by_fatfs(sectors, cluster);
        assert_eq!(u32::from(found.sectors_per_cluster) * BLOCK as u32, cluster);
        let mut rng = Rng(u64::from(cluster));
        let a = rng.bytes(12 * chunk + 123);
        let b = rng.bytes(9 * chunk + 7);
        let files: [(&str, &[u8]); 2] = [("LOG/00000005.BIN", &a), ("LOG/00000006.BIN", &b)];
        interleaved(&mut card, &found, &files, chunk);
        let first = log_entry(&card, &found, 5).cluster;
        let chain = chain_of(&card, &found, first);
        assert!(chain.windows(2).any(|w| w[1] != w[0] + 1), "{cluster}: the chain is broken up");
        let mut reader = mounted(&found);
        let mut driver = Driver::new(card);

        for (number, path, bytes) in [(5, files[0].0, &a), (6, files[1].0, &b)] {
            let want = fatfs_read(&driver.card, &found, path);
            assert!(&want == bytes, "{cluster}: fatfs reads what was written");
            assert!(pull(&mut driver, &mut reader, number) == Ok(want), "{cluster}: {path}");
        }
        // Random windows, back and forth, some past the end.
        for round in 0..300 {
            let (number, want) = if round % 2 == 0 { (5, &a) } else { (6, &b) };
            let offset = u32::try_from(rng.below(want.len() + 2000)).expect("fits");
            let len = 1 + rng.below(usize::from(longest(offset))) as u16;
            let got = driver.read(&mut reader, number, offset, len);
            let size = want.len() as u32;
            if offset >= size {
                assert_eq!(got, Err(Missing::PastEnd), "{cluster}: {offset}");
                continue;
            }
            let end = (offset + u32::from(len)).min(size) as usize;
            let got = got.expect("reads");
            assert!(got == want[offset as usize..end], "{cluster}: {offset}+{len}");
        }
        assert!(driver.writes.is_empty(), "nothing written");
    }
}

#[test]
fn reader_stops_at_entry_size_when_appender_is_mid_flush() {
    let (card, found) = small();
    let mut app = Appender::new();
    app.mount(&found, Policy { file_max: 64 << 20, keep_free_mb: 1 }).expect("mounts");
    let mut driver = Driver::new(card);
    let mut rng = Rng(0x5EED);
    driver.open(&mut app).expect("opens");
    let mut written = Vec::new();
    let mut reader = mounted(&found);
    for _ in 0..6 {
        let len = 1 + rng.below(app.room());
        let bytes = rng.bytes(len);
        let before = written.len();
        written.extend_from_slice(&bytes);
        driver.begin_flush(&mut app, &bytes);
        // A pull between every one of the flush's steps reads the old size or the new.
        loop {
            let pulled = pull(&mut driver, &mut reader, 1).expect("pulls");
            assert!(pulled.len() == before || pulled.len() == written.len(), "{}", pulled.len());
            assert!(pulled == written[..pulled.len()], "the bytes as flushed");
            if driver.step(&mut app).is_some() {
                break;
            }
        }
    }
    assert!(pull(&mut driver, &mut reader, 1) == Ok(written));
}

#[test]
fn reader_answers_gone_when_appender_deletes_file_between_data_and_recheck() {
    let (mut driver, mut app, found) = four_files();
    let mut reader = mounted(&found);
    reader.read(2, 0, 1000);
    let mut data = false;
    let result = loop {
        match reader.next() {
            Step::Read(lba) => {
                if data {
                    // The re-check: the writer deletes the file just before it.
                    driver.delete(&mut app, 2).expect("deletes");
                    assert!(app.deleted());
                }
                reader.fed(&driver.card.block(u64::from(lba)));
            }
            Step::Data { .. } => data = true,
            Step::Done(result) => break result,
            step => panic!("{step:?}: nothing is sent"),
        }
    };
    assert!(data, "the data was read");
    assert_eq!(result, Err(Missing::Gone));
    assert_eq!(driver.read(&mut reader, 2, 0, 1000), Err(Missing::NoFile));
    assert_eq!(driver.read(&mut reader, 3, 0, 1000), Ok(vec![3; 1000]));
}

#[test]
fn reader_answers_no_file_when_number_is_absent() {
    let (mut driver, mut app, found) = four_files();
    let mut reader = mounted(&found);
    assert_eq!(driver.read(&mut reader, 9, 0, 10), Err(Missing::NoFile));
    // A file read, then deleted: the cursor kept on it is checked, not believed.
    assert_eq!(driver.read(&mut reader, 1, 0, 10), Ok(vec![1; 10]));
    driver.delete(&mut app, 1).expect("deletes");
    assert_eq!(driver.read(&mut reader, 1, 10, 10), Err(Missing::NoFile));
}

#[test]
fn reader_answers_past_end_when_offset_is_at_or_past_size() {
    let (mut driver, mut app, found) = four_files();
    let mut reader = mounted(&found);
    assert_eq!(driver.read(&mut reader, 2, 1500, 10), Err(Missing::PastEnd));
    assert_eq!(driver.read(&mut reader, 2, 50_000, 10), Err(Missing::PastEnd));
    assert_eq!(driver.read(&mut reader, 2, 1499, 100), Ok(vec![2]), "stops at the size");
    // An empty file, as the writer opens one.
    driver.open(&mut app).expect("opens");
    assert_eq!(app.file(), Some(5));
    assert_eq!(driver.read(&mut reader, 5, 0, 1), Err(Missing::PastEnd));
}

#[test]
fn reader_faults_corrupt_when_chain_loops_or_reaches_free_cluster() {
    let (mut card, found) = small();
    create(&mut card, &found, &["LOG"], &[("LOG/00000001.BIN", &[1; 4096])]);
    let first = log_entry(&card, &found, 1).cluster;
    let chain = chain_of(&card, &found, first);
    assert_eq!(chain.len(), 8);
    let breaks = [
        ("a loop", (chain[5], chain[2])),
        ("a free cluster", (chain[3], 0)),
        ("a link out of range", (chain[3], found.clusters + 9)),
        ("an end before the size", (chain[3], EOC)),
    ];
    for (what, link) in breaks {
        let mut broken = card.clone();
        set_fat(&mut broken, &found, &[link]);
        let mut reader = mounted(&found);
        let mut driver = Driver::new(broken);
        assert_eq!(driver.read(&mut reader, 1, 0, 512), Ok(vec![1; 512]), "{what}: ahead of it");
        assert_eq!(driver.read(&mut reader, 1, 3584, 512), Err(Missing::Corrupt), "{what}");
        let sent = driver.read_steps.iter().any(|s| matches!(s, Step::Send { .. }));
        assert!(!sent, "{what}: nothing sent");
    }
}

#[test]
fn reader_scans_at_most_one_sector_when_walking_a_long_chain() {
    // 4,000 clusters of 512 bytes, over 31 FAT sectors.
    let (mut card, found) = small();
    let bytes: Vec<u8> = (0..4000 * 512).map(|i| (i / 512) as u8).collect();
    create(&mut card, &found, &["LOG"], &[("LOG/00000001.BIN", &bytes)]);
    let mut reader = mounted(&found);
    let mut driver = Driver::new(card.clone());
    // The driver checks every call against `SCAN_MAX`.
    let offset = 3999 * 512;
    assert!(driver.read(&mut reader, 1, offset, 512) == Ok(bytes[offset as usize..].to_vec()));
    assert_eq!(driver.max_scanned, SCAN_MAX, "a FAT sector is the most a call takes");

    // A chain that loops inside one FAT sector yields between steps too, and ends in a fault.
    let first = log_entry(&card, &found, 1).cluster;
    let chain = chain_of(&card, &found, first);
    let in_sector: Vec<u32> =
        chain.iter().copied().filter(|&c| sector_of(c) == sector_of(chain[10])).collect();
    let (from, to) = (*in_sector.last().expect("a cluster"), in_sector[0]);
    set_fat(&mut card, &found, &[(from, to)]);
    let mut reader = mounted(&found);
    let mut driver = Driver::new(card);
    assert_eq!(driver.read(&mut reader, 1, offset, 512), Err(Missing::Corrupt));
}

#[test]
fn reader_stops_with_misuse_when_driver_breaks_the_contract() {
    let mut reader = Reader::new();
    reader.list();
    assert_eq!(reader.next(), Step::Done(Err(Missing::Misuse)), "nothing mounted");

    let (card, found) = small();
    let mut reader = mounted(&found);
    let mut driver = Driver::new(card);
    assert_eq!(driver.read(&mut reader, 1, 0, 0), Err(Missing::Misuse), "no bytes");
    assert_eq!(driver.read(&mut reader, 1, 100, longest(0)), Err(Missing::Misuse), "too long");
    assert_eq!(driver.read(&mut reader, 1, 100, longest(100)), Err(Missing::NoFile));
    reader.list();
    assert!(matches!(reader.next(), Step::Read(_)), "the listing begun");
    reader.read(1, 0, 10);
    assert_eq!(reader.next(), Step::Done(Err(Missing::Misuse)), "a read begun mid-task");
    assert_eq!(driver.list(&mut reader), Ok(vec![]), "the next task runs");
}

#[test]
fn reader_never_panics_when_fed_random_blocks() {
    let layout = plan(1_048_576, 0x1234_ABCD).expect("the card takes the layout");
    let card = Card::formatted(&layout);
    let found = volume(&card.block(8192), 8192).expect("a FAT32 volume");
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut reader = mounted(&found);
    reader.list();
    for round in 0..50_000 {
        let step = reader.next();
        assert!(reader.scanned() <= SCAN_MAX);
        match step {
            Step::Read(_) => {
                let mut block = rng.block();
                // Some blocks look like directory sectors naming LOG or a log file.
                if round % 3 == 0 {
                    let name = if rng.below(2) == 0 { fat::LOG_DIR } else { *b"00000001BIN" };
                    block[..11].copy_from_slice(&name);
                    block[11] = [attr::DIR, attr::ARCHIVE, 0x0F, 0][rng.below(4)];
                    block[64] = 0;
                }
                reader.fed(&block);
            }
            Step::Data { .. } | Step::Page | Step::Send { .. } => {
                if rng.below(20) == 0 {
                    reader.fed(&rng.block());
                }
            }
            Step::Done(_) => match rng.below(6) {
                0 => reader.list(),
                1 => reader.mount(&found),
                2 => reader.reset(),
                _ => {
                    let offset = if rng.below(2) == 0 { rng.next() as u32 } else { 0 };
                    let len = rng.below(usize::from(SD_READ_MAX) + 2) as u16;
                    reader.read(1 + rng.below(3) as u32, offset, len);
                }
            },
        }
        assert!(reader.scanned() <= SCAN_MAX);
    }
}
