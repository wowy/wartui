//! The host link: wartui's link protocol over UART0, which the board's CH343 carries to the
//! host's USB.
//!
//! UART0 runs at [`HOST_BAUD`], 8N1, on GPIO37 (TX) and GPIO38 (RX), through UHCI's DMA and
//! with no flow control: the CH343's modem lines drive the P4's EN and GPIO35, so neither can
//! carry it. The P4 has one UHCI, and it goes to the link without flow control
//! (`src/link.rs` has the C6's side). `docs/p4-host-uart-findings.md` has what the link was
//! measured to carry.
//!
//! **The receive is one DMA transfer for the life of the link**, over a ring of
//! [`RX_DESCRIPTORS`] descriptors of [`RX_CHUNK`] bytes, as `firmware/p4-radio` reads its end of
//! the C6 link. An idle line or [`RX_READ_MAX`] bytes is a UHCI EOF, which closes the descriptor
//! it lands in. Every [`RX_POLL`] the reader takes the closed descriptors and hands each straight
//! back, so DMA keeps landing while the P4's one core works elsewhere. It is never re-armed
//! between frames, because arming resets the receive channel (esp-hal 1.2.2
//! `ChannelRx::do_prepare`): frames that arrive between one read's end and the next arm are lost
//! with no line error, up to three in a row while the core is busy
//! (`docs/p4-host-uart-findings.md`).
//!
//! **The ring holds about 80 ms of unbroken host bytes, or 128 bursts.** Each EOF closes a
//! descriptor however few bytes it holds, so the descriptor count bounds the bursts that land
//! while the reader is held, and the bytes bound a stream. Both are sized to outlast the P4's
//! longest stall, its own flash work.
//!
//! **The reader polls rather than awaiting the DMA's future.** That future clears every
//! interrupt bit when it returns and keeps its error to itself, so a DMA that stopped would read
//! as one more EOF. Polling leaves the channel's raw bits as the DMA set them. A stop, for want of
//! a descriptor, on a descriptor error or on an error EOF, is read before the drain, which then
//! takes everything; the restart that follows resets every descriptor and loses only what is in
//! flight. The poll costs a wake of the joined futures every millisecond, and a host frame waits
//! up to 1 ms more for its answer, about one of the CH343's USB frames.
//!
//! **A reader that loses its place restarts the receive too.** The P4 keeps the descriptors in
//! cached RAM, four to a cache line, and esp-hal hands one back by writing back its line, which
//! can carry a stale copy of a neighbor the DMA closed meanwhile; that neighbor then reads as the
//! DMA's for good (inferred, not seen on a bench: ESP-IDF reaches GDMA descriptors through an
//! uncached alias on this chip). So two looks in a row that saw the DMA close a descriptor and
//! found none restart it.
//!
//! **A write packs queued frames into one DMA buffer of up to [`HOST_CHUNK`] bytes, and is
//! polled to its end.** `wait_for_done` and `wait` both flush the UART, and the flush spins
//! without yielding until the FIFO is empty, which stops this whole task. `is_done` goes high
//! once the DMA has handed over the last byte, and `cancel` stops only the DMA channel, so the
//! FIFO's last bytes go out behind it and the next write lands after them.
//!
//! **The P4's own flash work holds this reader, not its DMA.** Interrupts stay off for about
//! 40 ms while the P4 erases or writes its own flash, and the ring lasts about twice that. The
//! link needs no flow control for it. An update of the P4's own image is the flash work a host
//! causes, and `wartui_proto::radio_link::update::Sender` waits for each sector's status and
//! rewinds on `next_offset` and on silence. A `SetFan`, `SetPool`, `SetWardriveEsp`, `SetSdLog`,
//! `SetPlanner` or `SetSdSpeed` writes one word for each setting it changes that the sector does
//! not hold, and one word in 1024 erases a sector first (`src/settings.rs`).
//! `Status.host_uart_errors` counts the looks that saw one or more line errors or restarted the
//! receive, not the errors themselves.
//!
//! **The gate opens on a host frame that decodes and closes after [`HOST_SILENCE`] without
//! one.** The P4 cannot see the CH343's DTR, so a frame is the only sign that someone reads.
//! Opening makes USB the owner of the host queue (`wartui_proto::host_owner`, `src/ble.rs`): it
//! clears both host queues, so a host never reads a backlog from before it attached, and
//! announces this life. While no host owns the queue nothing queues (`Shared::push_host`), and
//! closing drops any update session and the cached node image (`update::host_gone`,
//! `cache::host_gone`). The engine polls every 5 s, so three
//! polls go missing before the gate closes on a running host. The fleet planner runs whatever
//! the gate does: its reports are dropped while no host owns the queue, and the announcement that
//! opens it carries the current plan.
//!
//! **A central subscribed over Bluetooth, or a phone, can hold the queue instead** (`src/ble.rs`,
//! `src/wardrive_esp.rs`). A central's frames take [`take_frame`] too, from their own
//! accumulator; a phone's commands never do. This writer takes the queue only while USB holds it,
//! so it never writes a phone's lines to the CH343. Any UART0 frame but `Identify` takes the queue
//! from the central or the phone, so `wartui flash-bridge` always gets in. An `Identify` leaves it
//! where it is and is answered with one `Ready` written straight to UART0 ([`owe_ready`]), so a
//! port probe on the PC the bridge is plugged into costs the central or the phone nothing. Once
//! UART0's gate closes on silence, a central still subscribed takes the queue back.
//!
//! **The bootloader prints on UART0 at every boot**, at 115200 for about 250 ms, so a host
//! reads garbage after every reset. The host's framing resynchronizes on the next `0x00`.
//!
//! **A host frame confirms the P4's image on trial once the C6 has said hello**, and
//! `HostToBridge::Update` frames carry its next one; `src/update.rs` has both.

use core::cell::Cell;

use embassy_futures::join::join4;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::Async;
use esp_hal::dma::aligned::InternalMemory;
use esp_hal::dma::{DmaDescriptor, DmaRxStreamBuf, DmaTxBuf};
use esp_hal::peripherals::{DMA, UART0};
use esp_hal::uart::uhci::{UhciRx, UhciTx};
use static_cell::ConstStaticCell;
use wartui_firmware::phase::mark;
use wartui_firmware::reboot;
use wartui_proto::host_owner::{Effect, Input};
use wartui_proto::host_queue::HOST_CHUNK;
use wartui_proto::link::{
    BridgeToHost, FrameAccumulator, HOST_BAUD, HOST_SILENCE_SECS, HostOwner, HostToBridge,
    LoopPhase, MAX_HOST_FRAME, decode_host_frame, encode_frame,
};
use wartui_proto::radio_link::Down;

use crate::{Shared, now_ms};

/// Bytes in each of the receive ring's descriptors: four of the P4's 64-byte cache lines.
const RX_CHUNK: usize = 256;

/// Descriptors in the receive ring, and so the most bursts that can land between two drains.
const RX_DESCRIPTORS: usize = 128;

/// Bytes in the receive ring: 32 KiB, about 80 ms at [`HOST_BAUD`].
const RX_RING_LEN: usize = RX_CHUNK * RX_DESCRIPTORS;

/// The longest UHCI read: one ends at this many bytes or when the line goes idle, and its EOF
/// closes the descriptor it lands in. The hardware's limit is 4095.
pub const RX_READ_MAX: u16 = 4032;

/// How often the reader looks for closed receive descriptors.
const RX_POLL: Duration = Duration::from_millis(1);

/// The GDMA channel `main.rs` hands UHCI, `DMA_CH0`. The driver does not expose the number.
const RX_DMA_CHANNEL: usize = 0;

/// Looks in a row that saw the DMA close a descriptor and found none, after which the reader
/// restarts the receive. One such look is ordinary: a descriptor that closed during the last drain
/// was taken by it, after its bit was read.
const LOST_PLACE_LOOKS: u8 = 2;

/// How long the gate stays open without a host frame: three of the engine's 5 s status polls.
pub const HOST_SILENCE: Duration = Duration::from_secs(HOST_SILENCE_SECS as u64);

/// How long a `GetStatus` waits for the C6's counters before answering without fresh ones.
const STATUS_WAIT: Duration = Duration::from_millis(50);

/// How often a write looks for its end once its wire time has passed.
const WRITE_POLL: Duration = Duration::from_micros(100);

/// UART0 through UHCI, and its buffers. All static: a chunk is too large for a future's frame.
pub struct Bus {
    pub rx: UhciRx<'static, Async>,
    pub tx: UhciTx<'static, Async>,
    pub rx_ring: DmaRxStreamBuf,
    pub tx_buf: DmaTxBuf,
}

/// The receive ring, in static internal RAM. Call once.
pub fn rx_ring() -> DmaRxStreamBuf {
    static BYTES: ConstStaticCell<InternalMemory<[u8; RX_RING_LEN]>> =
        ConstStaticCell::new(InternalMemory::new([0; RX_RING_LEN]));
    static DESCRIPTORS: ConstStaticCell<InternalMemory<[DmaDescriptor; RX_DESCRIPTORS]>> =
        ConstStaticCell::new(InternalMemory::new([DmaDescriptor::EMPTY; RX_DESCRIPTORS]));
    DmaRxStreamBuf::new(DESCRIPTORS.take().get_mut().unsize(), BYTES.take().get_mut().unsize())
        .expect("receive ring")
}

/// UART0's side of the gate: when its host last sent a frame, and a `Ready` owed to it while a
/// central owns the queue. Whether the gate is open is the owner's (`Shared::owner`).
pub struct Presence {
    heard: Cell<Instant>,
    /// An `Identify` arrived while Bluetooth owns the queue: the writer sends one `Ready`.
    ready_owed: Cell<bool>,
}

impl Presence {
    pub const fn new() -> Self {
        Self { heard: Cell::new(Instant::from_ticks(0)), ready_owed: Cell::new(false) }
    }
}

/// Serve the host forever: the reader, the writer, the gate and the `GetStatus` answer.
pub async fn run(bus: Bus, shared: &Shared) -> ! {
    let Bus { rx, tx, rx_ring, tx_buf } = bus;
    join4(
        read_host(rx, rx_ring, shared),
        write_host(tx, tx_buf, shared),
        close_on_silence(shared),
        answer_status(shared),
    )
    .await
    .0
}

/// Read forever: arm the receive once, then every [`RX_POLL`] act on the frames that landed.
async fn read_host(rx: UhciRx<'static, Async>, ring: DmaRxStreamBuf, shared: &Shared) -> ! {
    let mut frames = FrameAccumulator::<MAX_HOST_FRAME>::new();
    let mut stream = rx.read(ring).map_err(|(err, ..)| err).expect("arm the UART receive");
    let mut lost_place = 0;
    loop {
        // Read before the drain: a stopped DMA lands nothing more, so the drain takes everything,
        // and a descriptor that closes after this read is either drained now or seen next time.
        let (stopped, closed) = take_rx_dma_state();
        let mut found = false;
        loop {
            // Up to the next EOF, so a descriptor an EOF closed empty is handed back too.
            let (bytes, eof) = stream.peek_until_eof();
            if bytes.is_empty() && !eof {
                break;
            }
            if !found {
                found = true;
                mark(LoopPhase::DrainLink);
            }
            let len = bytes.len();
            for &byte in bytes {
                if let Some(frame) = frames.push(byte) {
                    take_frame(frame, Source::Uart, shared);
                }
            }
            stream.consume(len);
        }
        lost_place = if closed && !found { lost_place + 1 } else { 0 };
        let restart = stopped || lost_place >= LOST_PLACE_LOOKS;
        if take_line_errors() || restart {
            shared.host_uart_errors.set(shared.host_uart_errors.get().wrapping_add(1));
        }
        if restart {
            let (rx, ring) = stream.cancel();
            stream = rx.read(ring).map_err(|(err, ..)| err).expect("restart the UART receive");
            lost_place = 0;
        }
        Timer::after(RX_POLL).await;
    }
}

/// Whether the receive DMA has stopped, for want of a descriptor, on a descriptor error or on an
/// error EOF, and whether it has closed a descriptor since the last call. Read from the channel's
/// raw interrupt bits: nothing awaits the DMA's future, and the interrupt handler only wakes one.
/// Clears only the closing bits; arming a transfer clears the rest.
fn take_rx_dma_state() -> (bool, bool) {
    let int = DMA::regs().in_int_ch(RX_DMA_CHANNEL);
    let raw = int.raw().read();
    let stopped = raw.in_dscr_empty().bit_is_set()
        || raw.in_dscr_err().bit_is_set()
        || raw.in_err_eof().bit_is_set();
    let (done, eof) = (raw.in_done().bit_is_set(), raw.in_suc_eof().bit_is_set());
    if done || eof {
        int.clr().write(|w| {
            w.in_done().bit(done);
            w.in_suc_eof().bit(eof)
        });
    }
    (stopped, done || eof)
}

/// Whether UART0 has seen a line error since the last call, as `UartRx::check_for_errors` reads
/// them; the running transfer holds the `UartRx`. Clears only the bits it read: UHCI's DMA path
/// uses no UART interrupts and nothing here awaits a UART future, so nothing else depends on
/// them. Resets the RX FIFO after an overflow, as `UartRx::check_for_errors` does.
/// `firmware/p4-radio/src/link.rs` reads its UART1 the same way.
fn take_line_errors() -> bool {
    let uart = UART0::regs();
    let raw = uart.int_raw().read();
    let (ovf, glitch, frame, parity) = (
        raw.rxfifo_ovf().bit_is_set(),
        raw.glitch_det().bit_is_set(),
        raw.frm_err().bit_is_set(),
        raw.parity_err().bit_is_set(),
    );
    let any = ovf || glitch || frame || parity;
    if any {
        uart.int_clr().write(|w| {
            w.rxfifo_ovf().bit(ovf);
            w.glitch_det().bit(glitch);
            w.frm_err().bit(frame);
            w.parity_err().bit(parity)
        });
    }
    if ovf {
        // Set, then clear, `rxfifo_rst`, each synced into the UART's clock domain.
        for reset in [true, false] {
            uart.conf0().modify(|_, w| w.rxfifo_rst().bit(reset));
            uart.reg_update().write(|w| w.reg_update().set_bit());
            while uart.reg_update().read().reg_update().bit_is_set() {
                core::hint::spin_loop();
            }
        }
    }
    any
}

/// Where a host frame came from.
#[derive(Clone, Copy)]
pub enum Source {
    /// UART0, whose frames feed the queue's owner.
    Uart,
    /// A central over Bluetooth, through the C6, which owns the queue: its subscription made it
    /// the owner.
    Bluetooth,
}

/// Decode one host frame, give the queue's owner a UART0 frame, and carry out the command: on
/// the P4, by queueing a record for a node, by passing a power-cycle to the carrier, or by
/// telling the fleet planner, which sends what it owes before the next frame is read
/// (`src/fleet.rs`).
///
/// Out of line: a decoded command is over 1 KB.
#[inline(never)]
pub fn take_frame(frame: &mut [u8], source: Source, shared: &Shared) {
    // Matched in place rather than moved out of the `Option`, which would copy it.
    let decoded = decode(frame);
    let Some(cmd) = &decoded else { return };
    let mut opened = false;
    let mut answered = false;
    if let Source::Uart = source {
        shared.presence.heard.set(Instant::now());
        let input = match cmd {
            HostToBridge::Identify => Input::UartIdentify,
            _ => Input::UartFrame,
        };
        let effects = crate::ble::own(shared, input);
        opened = effects.contains(&Effect::AttachUsb);
        answered = effects.contains(&Effect::ReadyOnUart);
    }
    let confirmed = crate::update::note_host_frame(shared);
    // The central keeps the queue, so the confirm's line goes to it.
    if answered {
        if confirmed {
            shared.flush_update_lines();
        }
        return;
    }
    // An `Identify` announces below, and the announcement carries the confirm's line. Any other
    // frame announces a host's arrival here, and says the line to a host already announced to.
    if !matches!(cmd, HostToBridge::Identify) {
        if opened {
            shared.announce();
        } else if confirmed {
            shared.flush_update_lines();
        }
    }
    mark(LoopPhase::Command);
    // Listed rather than caught, so a new command is a compile error until it is placed.
    match cmd {
        HostToBridge::Identify => shared.announce(),
        HostToBridge::GetStatus => shared.status_asked.signal(()),
        HostToBridge::Reset => reboot(),
        HostToBridge::GpsWrite { bytes } => crate::gps::write(shared, bytes),
        HostToBridge::Update(op) => crate::update::take(op, shared),
        HostToBridge::ToNode { slot, id, kind, body } => {
            crate::bus::to_node(shared, *slot, *id, *kind, body);
        }
        HostToBridge::PowerCycle { slot } => crate::carrier::request(shared, *slot),
        HostToBridge::CacheImage(op) => crate::cache::take(op, shared),
        HostToBridge::ToNodeChunk { slot, id, image, session, offset, len } => {
            crate::cache::to_node_chunk(shared, *slot, *id, *image, *session, *offset, *len);
        }
        HostToBridge::SetFan { duty } => crate::fan::set(shared, *duty),
        HostToBridge::SetPool { pool } => crate::settings::set_pool(shared, *pool),
        HostToBridge::StartScan { bluetooth } => crate::fleet::start(shared, *bluetooth),
        HostToBridge::StopScan => crate::fleet::stop(shared),
        HostToBridge::OpenPairing => crate::bonds::open_window(shared),
        HostToBridge::ClearBonds => crate::bonds::clear(shared),
        HostToBridge::SetWardriveEsp { on } => crate::settings::set_wardrive_esp(shared, *on),
        HostToBridge::FormatSd => crate::sd::request_format(shared),
        HostToBridge::SetSdLog { on } => crate::settings::set_sd_log(shared, *on),
        HostToBridge::SetPlanner { planner } => crate::settings::set_planner(shared, *planner),
        HostToBridge::SetSdSpeed { speed } => crate::settings::set_sd_speed(shared, *speed),
    }
}

/// USB took the queue: clear what was queued for another host, and start the silence timer.
pub fn open(shared: &Shared) {
    shared.host_attached();
    shared.host_arrived.signal(());
}

/// UART0's gate closed: drop any update session and the cached node image.
pub fn close(shared: &Shared) {
    crate::update::host_gone(shared);
    crate::cache::host_gone(shared);
}

/// Owe UART0 one `Ready` while a central owns the queue, which the writer sends without touching
/// the queue.
pub fn owe_ready(shared: &Shared) {
    shared.presence.ready_owed.set(true);
    shared.pushed.signal(());
}

/// The command `frame` carries, or `None` for one this P4 cannot read: a frame that does not
/// decode, or a code a later host sends. Either is skipped as though it never came, with no
/// attach, no presence and no confirm.
#[inline(never)]
fn decode(frame: &mut [u8]) -> Option<HostToBridge> {
    decode_host_frame(frame).ok().flatten()
}

/// Write queued frames to the host forever, a chunk at a time.
async fn write_host(mut tx: UhciTx<'static, Async>, mut buf: DmaTxBuf, shared: &Shared) -> ! {
    loop {
        buf.set_length(HOST_CHUNK);
        let chunk: &mut [u8; HOST_CHUNK] =
            buf.as_mut_slice().try_into().expect("the buffer holds a chunk");
        let n = if shared.presence.ready_owed.replace(false) {
            ready_frame(shared, chunk)
        } else if shared.owner.get().owner() != HostOwner::Usb {
            // A central or a phone holding the queue reads it through the C6 (`src/ble.rs`).
            0
        } else {
            shared.host.borrow_mut().next_chunk(chunk)
        };
        if n == 0 {
            shared.pushed.wait().await;
            continue;
        }
        buf.set_length(n);
        mark(LoopPhase::Pump);
        let write = tx.write(buf).map_err(|(err, ..)| err).expect("start a UART write");
        // Ten bits a byte: 8N1. No flow control, so the write ends close to its wire time.
        Timer::after(Duration::from_micros(n as u64 * 10 * 1_000_000 / HOST_BAUD as u64)).await;
        while !write.is_done() {
            Timer::after(WRITE_POLL).await;
        }
        (tx, buf) = write.cancel();
    }
}

/// Encode a `Ready` into `out` behind a `0x00`, which ends any frame a chunk left UART0's host
/// part-way through when the central took the queue. Returns its length, or 0 while the pair has
/// no `Ready` to give.
///
/// Out of line, for the encode buffer.
#[inline(never)]
fn ready_frame(shared: &Shared, out: &mut [u8; HOST_CHUNK]) -> usize {
    let ready = shared.pair.borrow().ready(now_ms(), crate::update::trial(shared));
    let Some(ready) = ready else { return 0 };
    out[0] = 0x00;
    encode_frame(&BridgeToHost::Ready(ready), &mut out[1..]).map_or(0, |len| 1 + len)
}

/// Tell the queue's owner once [`HOST_SILENCE`] passes without a UART0 frame while USB owns
/// it: UART0's gate closes, and a central still subscribed takes the queue back.
async fn close_on_silence(shared: &Shared) -> ! {
    let presence = &shared.presence;
    loop {
        if shared.owner.get().owner() != HostOwner::Usb {
            shared.host_arrived.wait().await;
            continue;
        }
        let deadline = presence.heard.get() + HOST_SILENCE;
        if Instant::now() < deadline {
            // A frame that arrives meanwhile moves the deadline, which the next pass reads.
            Timer::at(deadline).await;
            continue;
        }
        let _ = crate::ble::own(shared, Input::UartSilent);
    }
}

/// Answer each `GetStatus` with the C6's counters as fresh as [`STATUS_WAIT`] allows.
async fn answer_status(shared: &Shared) -> ! {
    loop {
        shared.status_asked.wait().await;
        shared.pair.borrow_mut().note_asked(crate::now_ms());
        shared.deadline_set.signal(());
        shared.radio_status.reset();
        let up = shared.pair.borrow().bridges();
        if up && shared.push_down(&Down::GetRadioStatus) {
            let _ = with_timeout(STATUS_WAIT, shared.radio_status.wait()).await;
        }
        shared.push_status();
    }
}
