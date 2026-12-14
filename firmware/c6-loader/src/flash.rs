//! The C6's flash, through `esp_hal::flash`.
//!
//! - **Two calls are `unsafe`, because the safe route does not reach.** esp-hal's erase and write
//!   need a range that is not mapped for instruction fetch or as immutable data.
//!   `esp-bootloader-esp-idf`'s `FlashRegion` makes them safe, but it needs an entry of the table
//!   on flash. The factory table has none for the bootloader, the table, our `trial` or a
//!   rehearsal's scratch span.
//! - **The running slot is refused first.** The only flash mapped as code or constants while the
//!   loader runs is its own slot: the one the table and `otadata` name (`first_flash::booted`) and
//!   the flash mapping confirms ([`mapped_from`]). The two can differ when the bootloader falls
//!   back from a slot it cannot boot, and an older bootloader confirms nothing. The slot is then
//!   one of the table's app slots, since the bootloader boots no other, and all of them are kept.
//!   [`Nor`] refuses an erase or a write that overlaps what [`Nor::protect`] names, and refuses
//!   all of flash until then.
//! - **Every write copies through RAM.** The embedded images live in flash, and the ROM's write
//!   routine must not read flash while it programs it.
//! - **Nothing here unlocks the chip.** The driver leaves the chip's block protection as it finds
//!   it, so the loader relies on the bootloader, and ESP-IDF's clears it before it starts an app.
//!   A chip ignores a write or an erase of a locked region, and no error says so. Reading back
//!   catches that: the app by its SHA-256, the bootloader and the table byte for byte, and an
//!   erase that no write follows as 0xFF.

use esp_hal::Blocking;
use esp_hal::flash::{
    Config, ConfigError, Error, Flash, flash_mmu_drom_entries, flash_mmu_entry_offset,
};
use esp_hal::peripherals::FLASH;
use wartui_proto::first_flash::{SECTOR, Span};

use crate::{Fault, SECTOR_LEN};

const WORD: usize = size_of::<u32>();
const SECTOR_WORDS: usize = SECTOR_LEN / WORD;

/// The flash offset the bootloader mapped the running app's first page from, or `None` when that
/// entry maps no flash.
///
/// ESP-IDF's bootloader maps the page its first flash segment starts in a second time, at the last
/// entry of the data window, for the app to find its slot by. The loader's image starts with that
/// segment, so the page is the slot's first. An ESP-IDF bootloader from before May 2024 maps
/// nothing there.
pub fn mapped_from() -> Option<u32> {
    flash_mmu_drom_entries().next_back().and_then(flash_mmu_entry_offset)
}

/// The flash, with the loader's own code and constants kept from every erase and write.
pub struct Nor<'d> {
    flash: Flash<'d, Blocking>,
    /// What no erase or write may touch: the whole address space until [`Nor::protect`].
    protected: Span,
}

impl<'d> Nor<'d> {
    /// Open the flash. Every erase and write is refused until [`Nor::protect`].
    pub fn new(flash: FLASH<'d>) -> Result<Self, ConfigError> {
        let flash = Flash::new(flash, Config::default())?;
        Ok(Self { flash, protected: Span { start: 0, end: u32::MAX } })
    }

    /// Allow erases and writes outside `span`. Soundness rests on it, so it must cover all flash
    /// mapped as code or immutable data: the slot `first_flash::booted` names, once
    /// [`mapped_from`] gives its offset, and otherwise every app slot of the table.
    pub fn protect(&mut self, span: Span) {
        self.protected = span;
    }

    /// Read `bytes.len()` bytes, any number, from `at`, a word-aligned offset.
    pub fn read(&mut self, at: u32, bytes: &mut [u8]) -> Result<(), Fault> {
        let mut words = [0; SECTOR_WORDS];
        let mut at = at;
        for chunk in bytes.chunks_mut(SECTOR_LEN) {
            let words = &mut words[..chunk.len().div_ceil(WORD)];
            self.flash.read(at, words).map_err(Fault::Read)?;
            for (to, word) in chunk.chunks_mut(WORD).zip(words) {
                to.copy_from_slice(&word.to_le_bytes()[..to.len()]);
            }
            // Past the end of the address space, the driver refuses the next read.
            at = at.saturating_add(SECTOR);
        }
        Ok(())
    }

    /// Erase `at`, whole sectors.
    #[allow(
        unsafe_code,
        reason = "esp-hal's flash erase is unsafe, and no safe region covers all the loader erases"
    )]
    pub fn erase(&mut self, at: Span) -> Result<(), Fault> {
        self.refuse_protected(at)?;
        // SAFETY: `self.protected` covers all flash mapped as code or immutable data, as `protect`
        // requires, and `at` does not overlap it.
        unsafe { self.flash.erase(at.start, at.end) }.map_err(Fault::Erase)
    }

    /// Write `bytes` at `at`, a word-aligned offset in erased flash, padding the last word with
    /// 0xFF.
    #[allow(
        unsafe_code,
        reason = "esp-hal's flash write is unsafe, and no safe region covers all the loader writes"
    )]
    pub fn write(&mut self, at: u32, bytes: &[u8]) -> Result<(), Fault> {
        let end = u32::try_from(bytes.len().next_multiple_of(WORD))
            .ok()
            .and_then(|len| at.checked_add(len))
            .ok_or(Fault::Write(Error::OutOfBounds))?;
        self.refuse_protected(Span { start: at, end })?;
        for (offset, chunk) in (at..end).step_by(SECTOR_LEN).zip(bytes.chunks(SECTOR_LEN)) {
            let mut words = [u32::MAX; SECTOR_WORDS];
            for (word, from) in words.iter_mut().zip(chunk.chunks(WORD)) {
                let mut padded = word.to_le_bytes();
                padded[..from.len()].copy_from_slice(from);
                *word = u32::from_le_bytes(padded);
            }
            let words = &words[..chunk.len().div_ceil(WORD)];
            // SAFETY: `self.protected` covers all flash mapped as code or immutable data, as
            // `protect` requires, and `words` ends by `end`, in the range found clear of it above.
            unsafe { self.flash.write(offset, words) }.map_err(Fault::Write)?;
        }
        Ok(())
    }

    /// Refuse a range that overlaps the protected span.
    fn refuse_protected(&self, at: Span) -> Result<(), Fault> {
        if at.start < self.protected.end && self.protected.start < at.end {
            return Err(Fault::Overlaps(self.protected));
        }
        Ok(())
    }
}
