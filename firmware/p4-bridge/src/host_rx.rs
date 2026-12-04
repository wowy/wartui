//! The host link's receive: UART0's bytes through UHCI's DMA into a ring of descriptors this
//! module owns, read through the P4's non-cacheable SRAM alias.
//!
//! **The receive is one DMA transfer for the life of the link**, over [`RX_DESCRIPTORS`]
//! descriptors of [`RX_CHUNK`] bytes, as `firmware/p4-radio` reads its end of the C6 link. An idle
//! line or [`RX_READ_MAX`] bytes is a UHCI EOF, which closes the descriptor it lands in, and a
//! full descriptor closes too. Every [`RX_POLL`] the reader takes the closed descriptors in order
//! and links each back on after the tail, so DMA keeps landing while the P4's one core works
//! elsewhere. It is never re-armed between frames, because arming resets the receive channel
//! (esp-hal 1.2.3 `ChannelRx::do_prepare`): frames that arrive between one read's end and the next
//! arm are lost with no line error (`docs/p4-host-uart-findings.md`).
//!
//! **The ring is ours, not esp-hal's `DmaRxStreamBuf`, because that buffer races the DMA on the
//! P4's cached SRAM.** Its `consume` invalidates the descriptor array, edits two descriptors and
//! writes the array back. Four 16-byte descriptors share a 64-byte cache line, so a neighbor the
//! DMA closes inside that window is written back as the stale DMA-owned copy, and the reader
//! waits on it for good. On 9D:6C the receive died that way after about 88,000 closes
//! (`docs/p4-host-uart-findings.md`). The C6 has no data cache, so the same buffer is sound there.
//!
//! **The DMA sees the ring's cached addresses, and the CPU only its non-cacheable alias.** HP L2MEM
//! at `0x4FF0_0000..0x4FFC_0000` is also mapped at the same address plus [`UNCACHED`], which the
//! CPU reaches without the cache (ESP32-P4 TRM v1.0, § 9.3.1, Table 9.3-1; ESP-IDF v6.1
//! `SOC_NON_CACHEABLE_OFFSET_SRAM`, and its `gdma_link.c`, which reaches GDMA descriptors the same
//! way). The link register and every descriptor's `buffer` and `next` hold the cached address,
//! which the DMA reads past the cache. Every CPU access to a descriptor or a byte is one volatile
//! word through the alias, so a descriptor write touches only its own word, and nothing needs
//! cache maintenance while the link runs. The DMA writes back only a descriptor's first word, so
//! the reader's write to a `next` never meets it.
//!
//! **The ring's cache lines are written back and invalidated once, before the first arm.** The
//! statics are zeroed through the cache at boot, so a dirty line for the ring could sit in the
//! cache and be evicted later over what the DMA wrote. After [`Ring::take`] nothing reaches the
//! ring through its cached address, so no line of it turns dirty again. The ring is aligned to
//! and sized in whole 64-byte lines, so it shares none with another static.
//!
//! **A relinked tail is announced with the GDMA's restart.** The DMA reads a descriptor's `next`
//! when it fetches the descriptor, so one parked on the old tail keeps the null it read after the
//! reader links more on. Setting `inlink_restart` makes it read that `next` again, whether it
//! is still receiving or has finished (TRM § 6.4.4). The reader sets it after a batch when the
//! descriptor the DMA last fetched (`in_dscr_bf0`) is one whose `next` the batch changed. With
//! descriptor burst on, which esp-hal always sets, that is the one after the descriptor it fills.
//! A DMA that ran out of descriptors did so on the old tail and resumes on the restart, so the
//! reader clears the channel's raw `in_dscr_empty` right after it, or the next poll would restart
//! the receive for a stall already recovered. A DMA the restart left stalled overflows UART0's
//! FIFO at the next host bytes, the host UART having no flow control, and the overflow restarts
//! the receive. The relink fires only when the ring is nearly full, which no bench has reached,
//! so that it resumes the DMA holds on paper (`docs/p4-host-uart-findings.md`). Restart and clear
//! are the reader's only writes to the channel while the link runs, a bus error's clear aside.
//!
//! **The reader polls rather than awaiting the DMA's future.** That future clears every
//! interrupt bit when it returns and keeps its error to itself, so a DMA that stopped would read
//! as one more EOF. A stop, for want of a descriptor, on a descriptor error, on an error EOF or
//! on a bus error, is read before the drain, which then takes everything; the restart that
//! follows relinks every descriptor and loses only what is in flight. The poll costs a wake of
//! the joined futures every millisecond, and a host frame waits up to 1 ms more for its answer,
//! about one of the CH343's USB frames.
//!
//! **A reader that loses its place restarts the receive too**, though with the cache out of the
//! way nothing should make it: its descriptor still the DMA's while the one after it is closed,
//! on two polls in a row. The DMA closes descriptors in order, so a healthy ring never shows
//! that. The reader reads the later descriptor first, so one the DMA closes between the two reads
//! cannot fake it, and a descriptor handed back reads as the DMA's, never as closed.
//!
//! **An overflow of UART0's RX FIFO restarts the receive as well.** The FIFO must be reset after
//! one, as `UartRx::check_for_errors` does, and the restart does it between cancelling the
//! transfer and arming the next, so no transfer runs over the FIFO it resets. Arming resets only
//! the GDMA channel, never the FIFO, so the reset cannot be left to it. Framing, parity and glitch
//! errors leave the receive running. Every restart, for a stop, a lost place or an overflow,
//! counts in `Status.host_uart_errors`, sends the host a line naming its reason, and drops the
//! frame in progress, which the restart cut.
//!
//! **The ring holds about 80 ms of unbroken host bytes, or 128 bursts.** Each EOF closes a
//! descriptor however few bytes it holds, so the descriptor count bounds the bursts that land
//! while the reader is held, and the bytes bound a stream. Both are sized to outlast the P4's
//! longest stall, its own flash work: interrupts stay off for about 40 ms while the P4 erases or
//! writes its flash. That holds on paper: no bench has yet shown the DMA landing every byte through
//! such a stall (`docs/p4-host-uart-findings.md`). An update of the P4's own image is
//! the flash work a host causes, and `wartui_proto::radio_link::update::Sender` waits for each
//! sector's status and rewinds on `next_offset` and on silence. A `SetFan`, `SetPool`,
//! `SetWardriveEsp`, `SetSdLog`, `SetPlanner` or `SetSdSpeed` writes one word for each setting it
//! changes that the sector does not hold, and one word in 1024 erases a sector first
//! (`src/settings.rs`). `Status.host_uart_errors` counts the polls that saw one or more line
//! errors or restarted the receive, not the errors themselves.

use core::fmt::Write as _;
use core::mem::{offset_of, size_of};
use core::sync::atomic::{Ordering, fence};

use embassy_time::{Duration, Timer};
use esp_hal::Async;
use esp_hal::dma::aligned::InternalMemory;
use esp_hal::dma::{BurstConfig, DmaDescriptor, DmaRxBuffer, Preparation};
use esp_hal::peripherals::{DMA, UART0};
use esp_hal::uart::uhci::UhciRx;
use static_cell::ConstStaticCell;
use wartui_firmware::phase::mark;
use wartui_proto::link::{FrameAccumulator, LogStr, LoopPhase, MAX_HOST_FRAME};

use crate::Shared;
use crate::host::{Source, take_frame};

/// Bytes in each of the receive ring's descriptors: four of the P4's 64-byte cache lines.
const RX_CHUNK: usize = 256;

/// Descriptors in the receive ring, and so the most bursts that can land between two drains.
const RX_DESCRIPTORS: usize = 128;

/// The longest UHCI read: one ends at this many bytes or when the line goes idle, and its EOF
/// closes the descriptor it lands in. The hardware's limit is 4095.
pub const RX_READ_MAX: u16 = 4032;

/// How often the reader looks for closed receive descriptors.
const RX_POLL: Duration = Duration::from_millis(1);

/// The GDMA channel `main.rs` hands UHCI, `DMA_CH0`. The driver does not expose the number.
const RX_DMA_CHANNEL: usize = 0;

/// Polls in a row that found the reader's place lost, taking nothing, before it restarts the
/// receive.
const LOST_PLACE_LOOKS: u8 = 2;

/// HP L2MEM, through the cache (ESP32-P4 TRM v1.0, Table 9.3-1).
const L2MEM: core::ops::Range<usize> = 0x4FF0_0000..0x4FFC_0000;

/// From an HP L2MEM address to the same byte without the cache (ESP-IDF v6.1
/// `SOC_NON_CACHEABLE_OFFSET_SRAM`).
const UNCACHED: usize = 0x4000_0000;

/// A descriptor's DW0: the DMA owns it.
const OWNER_DMA: u32 = 1 << 31;

/// A descriptor's DW0: where the length the DMA wrote starts, and its width.
const LENGTH_SHIFT: u32 = 12;
const LENGTH_MASK: u32 = 0xFFF;

/// DW0 of a descriptor handed to the DMA: its own, its buffer's size, no length and no EOF.
const DW0_EMPTY: u32 = OWNER_DMA | RX_CHUNK as u32;

/// The ring's descriptors and the bytes they point at, in one static.
#[repr(C)]
struct Memory {
    descriptors: [DmaDescriptor; RX_DESCRIPTORS],
    bytes: [[u8; RX_CHUNK]; RX_DESCRIPTORS],
}

const _: () = assert!(size_of::<Memory>().is_multiple_of(64), "whole cache lines");
const _: () = assert!(RX_CHUNK.is_multiple_of(4) && RX_CHUNK <= LENGTH_MASK as usize);

/// The receive ring, handed to UHCI as its read buffer. The reader's place lives here too, so a
/// re-arm starts it at the first descriptor.
pub struct Ring {
    /// The ring's address through the cache, the one the DMA is given.
    base: usize,
    /// The descriptor the reader takes next. The one before it is the tail, whose `next` is null.
    head: usize,
}

impl Ring {
    /// Take the ring's static, write back and invalidate its cache lines, and keep only its
    /// address. Panics on a second call.
    pub fn take() -> Self {
        static MEMORY: ConstStaticCell<InternalMemory<Memory>> =
            ConstStaticCell::new(InternalMemory::new(Memory {
                descriptors: [DmaDescriptor::EMPTY; RX_DESCRIPTORS],
                bytes: [[0; RX_CHUNK]; RX_DESCRIPTORS],
            }));
        let mut memory = MEMORY.take().get_mut();
        memory.writeback();
        memory.invalidate();
        let base = core::ptr::from_mut(memory.into_inner()).addr();
        assert!(
            L2MEM.start <= base && base + size_of::<Memory>() <= L2MEM.end,
            "the receive ring is in HP L2MEM"
        );
        Self { base, head: 0 }
    }

    /// Hand every descriptor the DMA has closed, from the reader's place on, to `take` with its
    /// bytes, then link it back on after the tail. Returns how many it took.
    fn drain(&mut self, mut take: impl FnMut(&[u8])) -> usize {
        let old_tail = prev(self.head);
        let mut chunk = [0u8; RX_CHUNK];
        let mut taken = 0;
        while taken < RX_DESCRIPTORS {
            let at = self.head;
            let dw0 = self.load(descriptor(at) + offset_of!(DmaDescriptor, flags));
            if dw0 & OWNER_DMA != 0 {
                break;
            }
            // The DMA writes the bytes before it hands the descriptor over.
            fence(Ordering::SeqCst);
            let len = (((dw0 >> LENGTH_SHIFT) & LENGTH_MASK) as usize).min(RX_CHUNK);
            for (word, out) in
                chunk[..len.next_multiple_of(4)].as_chunks_mut::<4>().0.iter_mut().enumerate()
            {
                *out = self.load(bytes(at) + 4 * word).to_le_bytes();
            }
            take(&chunk[..len]);
            self.recycle(at);
            self.head = next(at);
            taken += 1;
        }
        // A DMA that last fetched a descriptor whose `next` this batch changed may hold the null
        // it read there.
        let relinked = self
            .dma_fetched()
            .is_some_and(|at| (at + RX_DESCRIPTORS - old_tail) % RX_DESCRIPTORS < taken);
        if relinked {
            DMA::regs().ch(RX_DMA_CHANNEL).in_link().modify(|_, w| w.inlink_restart().set_bit());
            // After the restart: a stall on the old tail between a clear and the restart would
            // leave the bit raised for a DMA the restart resumes.
            DMA::regs()
                .in_int_ch(RX_DMA_CHANNEL)
                .clr()
                .write(|w| w.in_dscr_empty().clear_bit_by_one());
        }
        taken
    }

    /// Hand descriptor `at` back to the DMA as the new tail: emptied and ended first, then linked
    /// on after the old tail, which the DMA may be reading.
    fn recycle(&self, at: usize) {
        self.store(descriptor(at) + offset_of!(DmaDescriptor, next), 0);
        self.store(descriptor(at) + offset_of!(DmaDescriptor, flags), DW0_EMPTY);
        fence(Ordering::SeqCst);
        self.store(descriptor(prev(at)) + offset_of!(DmaDescriptor, next), self.dma_address(at));
        fence(Ordering::SeqCst);
    }

    /// Whether the reader has lost its place: its descriptor is the DMA's while the one after it
    /// is closed. The later one is read first, so a close between the reads cannot fake it.
    fn lost_place(&self) -> bool {
        let after = self.load(descriptor(next(self.head)) + offset_of!(DmaDescriptor, flags));
        fence(Ordering::SeqCst);
        let reader = self.load(descriptor(self.head) + offset_of!(DmaDescriptor, flags));
        reader & OWNER_DMA != 0 && after & OWNER_DMA == 0
    }

    /// The ring descriptor the DMA last fetched (`in_dscr_bf0`), or `None` for an address outside
    /// the ring. With descriptor burst on, the one after the descriptor it fills.
    fn dma_fetched(&self) -> Option<usize> {
        let addr =
            DMA::regs().ch(RX_DMA_CHANNEL).in_dscr_bf0().read().inlink_dscr_bf0().bits() as usize;
        let offset = addr.checked_sub(self.base + descriptor(0))?;
        let at = offset / size_of::<DmaDescriptor>();
        (offset.is_multiple_of(size_of::<DmaDescriptor>()) && at < RX_DESCRIPTORS).then_some(at)
    }

    /// The address the DMA is given for descriptor `at`.
    fn dma_address(&self, at: usize) -> u32 {
        (self.base + descriptor(at)) as u32
    }

    /// The word at `offset` into the ring, read through the non-cacheable alias.
    #[allow(
        unsafe_code,
        reason = "the ring's CPU accesses go through an alias no reference covers"
    )]
    fn load(&self, offset: usize) -> u32 {
        assert!(offset.is_multiple_of(4) && offset < size_of::<Memory>());
        let alias = core::ptr::with_exposed_provenance::<u32>(self.base + offset + UNCACHED);
        // SAFETY: `base` is the ring's static, which `take` proved lies inside HP L2MEM, and
        // `offset` is a word inside it, so `alias` is an aligned word of HP L2MEM's non-cacheable
        // mapping (TRM Table 9.3-1), the same bytes without the cache. The static was taken once,
        // and its reference given up in `take`, so no Rust reference reads or writes those bytes:
        // only this `Ring`, through the alias, and the DMA. Any bit pattern is a valid `u32`, so a
        // word the DMA is writing reads as one value or the other.
        unsafe { alias.read_volatile() }
    }

    /// Write the word at `offset` into the ring through the non-cacheable alias. Only the
    /// descriptors are written, and only with this ring's own sizes and addresses.
    #[allow(
        unsafe_code,
        reason = "the ring's CPU accesses go through an alias no reference covers"
    )]
    fn store(&self, offset: usize, value: u32) {
        assert!(offset.is_multiple_of(4) && offset < size_of::<Memory>());
        let alias = core::ptr::with_exposed_provenance_mut::<u32>(self.base + offset + UNCACHED);
        // SAFETY: as in `load`: `alias` is an aligned word of the ring's static through HP
        // L2MEM's non-cacheable mapping, and no Rust reference covers those bytes. What the word
        // tells the DMA is this module's to keep in bounds: every caller writes a descriptor's
        // DW0 with `RX_CHUNK` as its size, or its `buffer` or `next` with an address inside the
        // ring (`prepare`, `recycle`).
        unsafe { alias.write_volatile(value) }
    }
}

// SAFETY: every descriptor the DMA can reach is one of the ring's, and points at its own
// `RX_CHUNK` bytes of the same static with `RX_CHUNK` as its size, so the DMA writes nowhere
// else. The static lives for the program and belongs to this `Ring` alone (`take`), which the
// transfer holds while the DMA runs. `prepare` links every descriptor before the DMA starts, and
// the reader hands one back only once it has copied out what the DMA wrote.
#[allow(unsafe_code, reason = "UHCI reads only into an unsafe `DmaRxBuffer`")]
unsafe impl DmaRxBuffer for Ring {
    type View = Ring;
    type Final = Ring;

    /// Link every descriptor in order, emptied, and put the reader on the first. Idempotent.
    fn prepare(&mut self) -> Preparation {
        for at in 0..RX_DESCRIPTORS {
            let next = if at + 1 < RX_DESCRIPTORS { self.dma_address(at + 1) } else { 0 };
            self.store(descriptor(at) + offset_of!(DmaDescriptor, flags), DW0_EMPTY);
            self.store(
                descriptor(at) + offset_of!(DmaDescriptor, buffer),
                (self.base + bytes(at)) as u32,
            );
            self.store(descriptor(at) + offset_of!(DmaDescriptor, next), next);
        }
        self.head = 0;
        // The descriptors are in memory before the channel's registers start it.
        fence(Ordering::SeqCst);
        Preparation {
            start: core::ptr::with_exposed_provenance_mut(self.base + descriptor(0)),
            accesses_psram: false,
            burst_transfer: BurstConfig::default(),
            // A descriptor is linked only once it is the DMA's, so a CPU-owned one in the chain is
            // an error the reader should see as a stop.
            check_owner: Some(true),
            auto_write_back: true,
        }
    }

    fn into_view(self) -> Ring {
        self
    }

    fn from_view(view: Ring) -> Ring {
        view
    }
}

/// Read forever: arm the receive once, then every [`RX_POLL`] act on the frames that landed.
pub async fn read(rx: UhciRx<'static, Async>, ring: Ring, shared: &Shared) -> ! {
    let mut frames = FrameAccumulator::<MAX_HOST_FRAME>::new();
    let mut stream = rx.read(ring).map_err(|(err, ..)| err).expect("arm the UART receive");
    let mut lost_looks = 0;
    loop {
        // Read before the drain: a stopped DMA lands nothing more, so the drain takes everything.
        let stop = take_stop();
        let mut marked = false;
        let taken = stream.drain(|bytes| {
            if !marked {
                marked = true;
                mark(LoopPhase::DrainLink);
            }
            for &byte in bytes {
                if let Some(frame) = frames.push(byte) {
                    take_frame(frame, Source::Uart, shared);
                }
            }
        });
        let lost = stream.lost_place();
        lost_looks = match lost {
            true if taken == 0 => lost_looks + 1,
            true => 1,
            false => 0,
        };
        let errors = take_line_errors();
        let mut line = LogStr::new();
        if let Some(reason) = stop {
            let _ = write!(line, "host UART receive stopped ({reason}); restarted");
        } else if errors == LineErrors::Overflow {
            let _ = write!(line, "host UART receive overflowed; restarted");
        } else if lost && lost_looks >= LOST_PLACE_LOOKS {
            let at = stream.head;
            let _ = write!(
                line,
                "host UART reader lost its place: {at} the DMA's, {} closed",
                next(at)
            );
            if let Some(fetched) = stream.dma_fetched() {
                let _ = write!(line, ", DMA fetched {fetched}");
            }
            let _ = write!(line, "; restarted");
        }
        let restart = !line.is_empty();
        if errors != LineErrors::Clean || restart {
            shared.host_uart_errors.set(shared.host_uart_errors.get().wrapping_add(1));
        }
        if restart {
            shared.push_log(&line);
            let (rx, ring) = stream.cancel();
            if errors == LineErrors::Overflow {
                reset_rx_fifo();
            }
            stream = rx.read(ring).map_err(|(err, ..)| err).expect("restart the UART receive");
            lost_looks = 0;
            frames.reset();
        }
        Timer::after(RX_POLL).await;
    }
}

/// Why the receive DMA has stopped, or `None` while it runs: for want of a descriptor, on a
/// descriptor error, on an error EOF or on a bus error. Read from the channel's raw interrupt
/// bits: nothing awaits the DMA's future, and the interrupt handler only wakes one. Arming a
/// transfer clears all but the bus error, which this clears, and a relink clears the want of a
/// descriptor it recovers (`Ring::drain`).
fn take_stop() -> Option<&'static str> {
    let int = DMA::regs().in_int_ch(RX_DMA_CHANNEL);
    let raw = int.raw().read();
    if raw.in_ahbinf_resp_err().bit_is_set() {
        int.clr().write(|w| w.in_ahbinf_resp_err().clear_bit_by_one());
        Some("bus error")
    } else if raw.in_dscr_empty().bit_is_set() {
        Some("no descriptor")
    } else if raw.in_dscr_err().bit_is_set() {
        Some("descriptor error")
    } else if raw.in_err_eof().bit_is_set() {
        Some("error EOF")
    } else {
        None
    }
}

/// The line errors UART0 has seen since the last [`take_line_errors`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum LineErrors {
    /// None.
    Clean,
    /// Framing, parity or glitch errors, and no overflow.
    Errors,
    /// An RX FIFO overflow, with or without other errors.
    Overflow,
}

/// The line errors UART0 has seen since the last call, as `UartRx::check_for_errors` reads them;
/// the running transfer holds the `UartRx`. Clears only the bits it read: UHCI's DMA path uses no
/// UART interrupts and nothing here awaits a UART future, so nothing else depends on them.
/// `firmware/p4-radio/src/link.rs` reads its UART1 the same way.
fn take_line_errors() -> LineErrors {
    let uart = UART0::regs();
    let raw = uart.int_raw().read();
    let (ovf, glitch, frame, parity) = (
        raw.rxfifo_ovf().bit_is_set(),
        raw.glitch_det().bit_is_set(),
        raw.frm_err().bit_is_set(),
        raw.parity_err().bit_is_set(),
    );
    if !(ovf || glitch || frame || parity) {
        return LineErrors::Clean;
    }
    uart.int_clr().write(|w| {
        w.rxfifo_ovf().bit(ovf);
        w.glitch_det().bit(glitch);
        w.frm_err().bit(frame);
        w.parity_err().bit(parity)
    });
    if ovf { LineErrors::Overflow } else { LineErrors::Errors }
}

/// Reset UART0's RX FIFO after an overflow, as `UartRx::check_for_errors` does: set, then clear,
/// `rxfifo_rst`, each synced into the UART's clock domain. Called with no transfer running.
fn reset_rx_fifo() {
    let uart = UART0::regs();
    for reset in [true, false] {
        uart.conf0().modify(|_, w| w.rxfifo_rst().bit(reset));
        uart.reg_update().write(|w| w.reg_update().set_bit());
        while uart.reg_update().read().reg_update().bit_is_set() {
            core::hint::spin_loop();
        }
    }
}

/// Descriptor `at`'s offset into the ring's static.
const fn descriptor(at: usize) -> usize {
    offset_of!(Memory, descriptors) + at * size_of::<DmaDescriptor>()
}

/// Descriptor `at`'s bytes' offset into the ring's static.
const fn bytes(at: usize) -> usize {
    offset_of!(Memory, bytes) + at * RX_CHUNK
}

/// The descriptor after `at`, in the ring's order.
const fn next(at: usize) -> usize {
    (at + 1) % RX_DESCRIPTORS
}

/// The descriptor before `at`, in the ring's order.
const fn prev(at: usize) -> usize {
    (at + RX_DESCRIPTORS - 1) % RX_DESCRIPTORS
}
