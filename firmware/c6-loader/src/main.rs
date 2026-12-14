//! The C6 loader: lands `firmware/p4-radio` on a factory P4-WIFI6's C6 from ESP-Hosted's OTA slot.
//!
//! - **It plans from the table it boots under.** The factory table and `otadata` say which slot
//!   holds the loader, and `wartui_proto::first_flash::plan` refuses any write of ours that lands
//!   on it. The live flash mapping has to confirm that slot. All reads and checks come before the
//!   first write.
//! - **A refusal undoes the switch.** Once the table and `otadata` name a slot, every refusal
//!   before the first write erases the newest `otadata` entry. That boots ESP-Hosted again, so a
//!   C6 this loader cannot set up is left as it shipped. A slot the mapping does not confirm, a
//!   refused plan, a damaged embedded image and a rehearsal's failed write test all end there. So
//!   does a bootloader or table without its magic: a write of either at 0x0 or 0x8000 would leave
//!   a C6 that boots nothing. The `failed` line says when there is no entry to erase, or the erase
//!   fails.
//! - **No other failure is undone.** Before a slot is named, nothing is written, and the next
//!   reset runs the loader again: the driver cannot identify the flash chip, the table or
//!   `otadata` does not read, or the table has no `otadata` or no slot to boot. A failed step of
//!   the real run leaves what a power cut in that step would.
//! - **An erase is done when it reads back blank.** A chip ignores an erase of a locked region, so
//!   [`clear`] reads back each erase that no write follows. Without that, a locked `otadata` would
//!   report a switch that never happened.
//! - **The writes follow #395's order.** Until our table is written, the factory table and
//!   `otadata` boot the loader, so a power cut restarts it. After that a cut boots p4-radio:
//!   `otadata` still names `ota_1`, no image starts where our table puts it, and the bootloader
//!   falls back to `ota_0`. Only a cut while the bootloader or the table is written needs the
//!   header.
//! - **Every erase and write goes through [`Nor`]**, which refuses the running slot before its
//!   `unsafe` call, so a wrong plan cannot reach the code that runs. `flash.rs` has the argument.
//! - **A rehearsal runs the write path into free flash.** It erases, writes and reads back each
//!   image as the real run does, at [`first_flash::scratch`]'s span, which no table uses, then
//!   erases it. So a rehearsal on silicon proves the writes, not only the plan.
//! - **`start` says which build runs.** A rehearsal sends `start rehearsal`, so the host can tell
//!   it from the build that writes.
//! - **`failed` repeats and never resets.** The P4 opens its UART only after resetting the C6, and
//!   a reset would rerun a flow that has already refused.

#![no_std]
#![no_main]

use core::fmt::{self, Write as _};

use esp_hal::Blocking;
use esp_hal::delay::Delay;
use esp_hal::flash::{ConfigError, Error};
use esp_hal::main;
use esp_hal::uart::{Config, Uart};
use sha2::{Digest, Sha256};
use wartui_proto::first_flash::{
    self, ENTRY_MAGIC, IMAGE_MAGIC, Partition, Plan, Refusal, SECTOR, Span, TABLE_AT, TABLE_LEN,
};

mod flash;

mod bundle {
    include!(concat!(env!("OUT_DIR"), "/bundle.rs"));
}

use bundle::{APP, APP_SHA256, BOOTLOADER, TABLE};
use flash::Nor;

esp_bootloader_esp_idf::esp_app_desc!();

/// An app partition's type.
const APP_KIND: u8 = 0;
/// The `otadata` partition's type and subtype, as the bootloader finds it.
const DATA: u8 = 1;
const OTA: u8 = 0;
const SECTOR_LEN: usize = SECTOR as usize;

// The bundle's lengths are the spans `plan` erases for them.
const _: () = assert!(first_flash::BOOTLOADER.start == 0 && first_flash::BOOTLOADER.end == 0x8000);
const _: () = assert!(SECTOR == 0x1000);

/// Nothing reaches the UART from here, and a reset could rerun a half-done flow.
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let uart = Uart::new(p.UART1, Config::default().with_baudrate(115_200))
        .expect("115200 8N1 suits UART1")
        .with_tx(p.GPIO20)
        .with_rx(p.GPIO18);
    let mut link = Link(uart);
    let delay = Delay::new();

    link.line(format_args!(
        "{}",
        if cfg!(feature = "rehearse") { "start rehearsal" } else { "start" }
    ));
    // Opened after `start`, so the host hears of a chip the driver cannot identify.
    let result = Nor::new(p.FLASH).map_err(Failure::Chip);
    let failure = match result.and_then(|mut flash| run(&mut flash, &mut link)) {
        Ok(done) => {
            link.line(format_args!("{done}"));
            delay.delay_millis(100);
            esp_hal::system::software_reset()
        }
        Err(failure) => failure,
    };
    loop {
        link.line(format_args!("failed {failure}"));
        delay.delay_millis(5000);
    }
}

/// The checks, then the rehearsal or the writes.
fn run(flash: &mut Nor<'_>, link: &mut Link) -> Result<Done, Failure> {
    let factory = Factory::read(flash)?;
    let running = first_flash::booted(&factory.table, &factory.entries).ok_or(Failure::NoSlot)?;
    let mapped = flash::mapped_from();
    if mapped != Some(running.offset) {
        // The bootloader boots only an app slot of this table, so one of them is the loader's.
        flash.protect(factory.app_slots(running));
        let undo = factory.undo(flash);
        return Err(Failure::NotMapped { named: running.span(), mapped, undo });
    }
    flash.protect(running.span());
    let app_len = u32::try_from(APP.len()).unwrap_or(u32::MAX);
    let plan = match first_flash::plan(TABLE, running, app_len) {
        Ok(plan) => plan,
        Err(refusal) => return Err(Failure::Refused(refusal, factory.undo(flash))),
    };
    let sha256: [u8; 32] = Sha256::digest(APP).into();
    if sha256 != APP_SHA256 {
        return Err(Failure::Damaged(factory.undo(flash)));
    }
    if BOOTLOADER[0] != IMAGE_MAGIC {
        return Err(Failure::NoMagic("bootloader", factory.undo(flash)));
    }
    if TABLE[..2] != ENTRY_MAGIC {
        return Err(Failure::NoMagic("partition table", factory.undo(flash)));
    }
    if cfg!(feature = "rehearse") {
        rehearse(flash, link, &plan, &factory, running)
    } else {
        land(flash, link, &plan)
    }
}

/// Report each write, test the write path in free flash, then boot ESP-Hosted again.
fn rehearse(
    flash: &mut Nor<'_>,
    link: &mut Link,
    plan: &Plan,
    factory: &Factory,
    running: Partition,
) -> Result<Done, Failure> {
    for step in steps(plan) {
        link.line(format_args!("step would {step}"));
    }
    match first_flash::scratch(&factory.table, running, plan, test_len()) {
        Ok(span) => test_write(flash, link, span)
            .map_err(|(step, fault)| Failure::Tested(step, fault, factory.undo(flash)))?,
        Err(why) => link.line(format_args!("step skip the write test: {why}")),
    }
    let at = factory.newest().ok_or(Failure::NoEntry)?;
    let step = Step { text: "erase the otadata entry", at };
    link.line(format_args!("step {step}"));
    clear(flash, at).map_err(|fault| Failure::Step(step, fault))?;
    Ok(Done::Rehearsed)
}

/// `bytes`' length rounded up to a sector.
fn sectors(bytes: &[u8]) -> u32 {
    first_flash::sectors(u32::try_from(bytes.len()).unwrap_or(u32::MAX))
}

/// The write test's length: the app, the bootloader and the table, each rounded up to a sector.
fn test_len() -> u32 {
    sectors(APP).saturating_add(sectors(BOOTLOADER)).saturating_add(sectors(TABLE))
}

/// Write each image into `span` as [`land`] writes it, then erase `span`.
fn test_write(flash: &mut Nor<'_>, link: &mut Link, span: Span) -> Result<(), (Step, Fault)> {
    let mut start = span.start;
    let mut next = |bytes: &[u8]| {
        let at = Span { start, end: start.saturating_add(sectors(bytes)) };
        start = at.end;
        at
    };
    let app = Step { text: "test-write the radio image", at: next(APP) };
    let bootloader = Step { text: "test-write the bootloader", at: next(BOOTLOADER) };
    let table = Step { text: "test-write the partition table", at: next(TABLE) };
    let blank = Step { text: "erase the write test", at: span };
    let mut step = |step: Step, work: &mut dyn FnMut(&mut Nor<'_>) -> Result<(), Fault>| {
        link.line(format_args!("step {step}"));
        work(flash).map_err(|fault| (step, fault))
    };
    step(app, &mut |flash| {
        flash.erase(app.at)?;
        flash.write(app.at.start, APP)?;
        if hash(flash, app.at.start, APP.len())? == APP_SHA256 { Ok(()) } else { Err(Fault::Hash) }
    })?;
    step(bootloader, &mut |flash| rewrite(flash, bootloader.at, BOOTLOADER))?;
    step(table, &mut |flash| rewrite(flash, table.at, TABLE))?;
    step(blank, &mut |flash| clear(flash, blank.at))
}

/// #395 § "Order of writes", steps 1 to 6.
fn land(flash: &mut Nor<'_>, link: &mut Link, plan: &Plan) -> Result<Done, Failure> {
    let [app, check, trial, bootloader, table, otadata] = steps(plan);
    let mut step = |step: Step, work: &mut dyn FnMut(&mut Nor<'_>) -> Result<(), Fault>| {
        link.line(format_args!("step {step}"));
        work(flash).map_err(|fault| Failure::Step(step, fault))
    };
    step(app, &mut |flash| {
        flash.erase(app.at)?;
        flash.write(app.at.start, APP)
    })?;
    step(check, &mut |flash| {
        if hash(flash, app.at.start, APP.len())? == APP_SHA256 { Ok(()) } else { Err(Fault::Hash) }
    })?;
    step(trial, &mut |flash| clear(flash, trial.at))?;
    step(bootloader, &mut |flash| rewrite(flash, bootloader.at, BOOTLOADER))?;
    step(table, &mut |flash| rewrite(flash, table.at, TABLE))?;
    step(otadata, &mut |flash| clear(flash, otadata.at))?;
    Ok(Done::Landed)
}

/// The six steps, named as their `step` lines name them.
fn steps(plan: &Plan) -> [Step; 6] {
    [
        Step { text: "write the radio image", at: plan.app },
        Step { text: "check the radio image", at: plan.app },
        Step { text: "erase trial", at: plan.trial },
        Step { text: "write the bootloader", at: plan.bootloader },
        Step { text: "write the partition table", at: plan.table },
        Step { text: "erase otadata", at: plan.otadata },
    ]
}

/// What the factory table and its `otadata` hold at boot.
struct Factory {
    table: [u8; TABLE_LEN],
    /// Where `otadata` starts.
    otadata: u32,
    /// The first entry of each `otadata` sector.
    entries: [[u8; 32]; 2],
}

impl Factory {
    fn read(flash: &mut Nor<'_>) -> Result<Self, Failure> {
        let mut table = [0; TABLE_LEN];
        let at = Span { start: TABLE_AT, end: TABLE_AT + TABLE_LEN as u32 };
        flash
            .read(TABLE_AT, &mut table)
            .map_err(|fault| Failure::Step(Step { text: "read the partition table", at }, fault))?;
        let otadata = first_flash::partitions(&table)
            .find(|p| p.kind == DATA && p.subtype == OTA)
            .ok_or(Failure::NoOtadata)?;
        let mut entries = [[0; 32]; 2];
        for (sector, entry) in (0..).zip(entries.iter_mut()) {
            flash.read(otadata.offset + sector * SECTOR, entry).map_err(|fault| {
                Failure::Step(Step { text: "read otadata", at: otadata.span() }, fault)
            })?;
        }
        Ok(Factory { table, otadata: otadata.offset, entries })
    }

    /// From the lowest start to the highest end of `named` and every app partition.
    fn app_slots(&self, named: Partition) -> Span {
        first_flash::partitions(&self.table).filter(|p| p.kind == APP_KIND).fold(
            named.span(),
            |all, p| Span { start: all.start.min(p.span().start), end: all.end.max(p.span().end) },
        )
    }

    /// The sector holding the newest entry, which names the slot to boot.
    fn newest(&self) -> Option<Span> {
        let sector = u32::try_from(first_flash::newest(&self.entries)?).ok()?;
        let start = self.otadata + sector * SECTOR;
        Some(Span { start, end: start + SECTOR })
    }

    /// Erase that entry, so ESP-Hosted boots next.
    fn undo(&self, flash: &mut Nor<'_>) -> Undo {
        match self.newest() {
            None => Undo::Nothing,
            Some(at) => match clear(flash, at) {
                Ok(()) => Undo::Selected,
                Err(fault) => Undo::Failed(at, fault),
            },
        }
    }
}

/// Read `bytes.len()` bytes back from `at` and compare.
fn verify(flash: &mut Nor<'_>, at: u32, bytes: &[u8]) -> Result<(), Fault> {
    let mut back = [0; SECTOR_LEN];
    for (offset, chunk) in (at..).step_by(SECTOR_LEN).zip(bytes.chunks(SECTOR_LEN)) {
        let back = &mut back[..chunk.len()];
        flash.read(offset, back)?;
        if back != chunk {
            return Err(Fault::Differs);
        }
    }
    Ok(())
}

/// Erase `at`, whole sectors, and read it back as 0xFF.
fn clear(flash: &mut Nor<'_>, at: Span) -> Result<(), Fault> {
    flash.erase(at)?;
    let mut back = [0; SECTOR_LEN];
    for offset in (at.start..at.end).step_by(SECTOR_LEN) {
        flash.read(offset, &mut back)?;
        if back.iter().any(|&byte| byte != 0xFF) {
            return Err(Fault::NotBlank);
        }
    }
    Ok(())
}

/// Erase `at`, write `bytes` over it and read them back.
fn rewrite(flash: &mut Nor<'_>, at: Span, bytes: &[u8]) -> Result<(), Fault> {
    flash.erase(at)?;
    flash.write(at.start, bytes)?;
    verify(flash, at.start, bytes)
}

/// SHA-256 of `len` bytes of flash from `at`, read a sector at a time.
fn hash(flash: &mut Nor<'_>, at: u32, len: usize) -> Result<[u8; 32], Fault> {
    let mut sha = Sha256::new();
    let mut back = [0; SECTOR_LEN];
    let mut offset = at;
    let mut left = len;
    while left > 0 {
        let n = left.min(SECTOR_LEN);
        flash.read(offset, &mut back[..n])?;
        sha.update(&back[..n]);
        offset += SECTOR;
        left -= n;
    }
    Ok(sha.finalize().into())
}

/// The link UART: TX GPIO20 to the P4's GPIO14, 115200 8N1.
struct Link(Uart<'static, Blocking>);

impl Link {
    /// One `c6-loader: ` line, sent before this returns.
    fn line(&mut self, args: fmt::Arguments<'_>) {
        let _ = write!(self, "c6-loader: {args}\r\n");
        let _ = self.0.flush();
    }
}

impl fmt::Write for Link {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut rest = s.as_bytes();
        while !rest.is_empty() {
            let sent = self.0.write(rest).map_err(|_| fmt::Error)?;
            rest = rest.get(sent..).unwrap_or_default();
        }
        Ok(())
    }
}

/// How the flow ended well.
enum Done {
    Landed,
    Rehearsed,
}

impl fmt::Display for Done {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Done::Landed => f.write_str("done"),
            Done::Rehearsed => f.write_str("done rehearsal"),
        }
    }
}

/// One step and the flash it touches: `write the bootloader at 0x0..0x8000`.
#[derive(Clone, Copy)]
struct Step {
    text: &'static str,
    at: Span,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {}", self.text, self.at)
    }
}

/// What went wrong within a step.
enum Fault {
    Erase(Error),
    Write(Error),
    Read(Error),
    /// The range reaches this span, which holds the loader.
    Overlaps(Span),
    NotBlank,
    Differs,
    Hash,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Erase(e) => write!(f, "the erase failed ({e:?})"),
            Fault::Write(e) => write!(f, "the write failed ({e:?})"),
            Fault::Read(e) => write!(f, "the read failed ({e:?})"),
            Fault::Overlaps(span) => write!(f, "it overlaps {span}, where this loader runs"),
            Fault::NotBlank => f.write_str("the read-back is not blank"),
            Fault::Differs => f.write_str("the read-back differs"),
            Fault::Hash => f.write_str("the read-back's SHA-256 differs"),
        }
    }
}

/// What erasing the newest `otadata` entry did.
enum Undo {
    Selected,
    Nothing,
    Failed(Span, Fault),
}

/// The tail of a `failed` line that undid the switch.
impl fmt::Display for Undo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Undo::Selected => f.write_str(", and ESP-Hosted is selected again"),
            Undo::Nothing => f.write_str(", and otadata holds no entry to erase"),
            Undo::Failed(at, fault) => write!(f, ", and erasing otadata at {at} failed: {fault}"),
        }
    }
}

/// The text after `c6-loader: failed `.
enum Failure {
    Chip(ConfigError),
    NoOtadata,
    NoSlot,
    /// The table and `otadata` name the slot `named`, and the bootloader mapped the loader from
    /// `mapped`.
    NotMapped {
        named: Span,
        mapped: Option<u32>,
        undo: Undo,
    },
    NoEntry,
    Refused(Refusal, Undo),
    Damaged(Undo),
    /// The embedded image named here lacks its magic.
    NoMagic(&'static str, Undo),
    Step(Step, Fault),
    /// A rehearsal's write test failed at this step.
    Tested(Step, Fault, Undo),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Chip(e) => write!(f, "the flash chip was not identified ({e:?})"),
            Failure::NoOtadata => f.write_str("the running partition table has no otadata"),
            Failure::NoSlot => f.write_str("no app slot boots under this table"),
            Failure::NotMapped { named, mapped: Some(at), undo } => write!(
                f,
                "this loader runs from {at:#x}, not the slot at {named} that otadata selects{undo}"
            ),
            Failure::NotMapped { named, mapped: None, undo } => write!(
                f,
                "no flash mapping says this loader runs from the slot at {named} that otadata \
                 selects{undo}"
            ),
            Failure::NoEntry => f.write_str("otadata holds no entry to erase"),
            Failure::Refused(refusal, undo) => write!(f, "{refusal}{undo}"),
            Failure::Damaged(undo) => write!(f, "the embedded image is damaged{undo}"),
            Failure::NoMagic(what, undo) => write!(f, "the embedded {what} lacks its magic{undo}"),
            Failure::Step(step, fault) => write!(f, "{step}, {fault}"),
            Failure::Tested(step, fault, undo) => write!(f, "{step}, {fault}{undo}"),
        }
    }
}
