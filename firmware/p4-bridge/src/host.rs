//! The host link: wartui's link protocol over UART0, which the board's CH343 carries to the
//! host's USB.
//!
//! UART0 runs at [`HOST_BAUD`], 8N1, on GPIO37 (TX) and GPIO38 (RX), through UHCI's DMA and
//! with no flow control: the CH343's modem lines drive the P4's EN and GPIO35, so neither can
//! carry it. The P4 has one UHCI, and it goes to the link without flow control
//! (`src/link.rs` has the C6's side). `docs/p4-host-uart-findings.md` has what the link was
//! measured to carry.
//!
//! **The receive is `src/host_rx.rs`'s**: one DMA transfer for the life of the link, over a
//! ring of descriptors the CPU reaches only through the P4's non-cacheable SRAM alias.
//!
//! **A write packs queued frames into one DMA buffer of up to [`HOST_CHUNK`] bytes, and is
//! polled to its end.** `wait_for_done` and `wait` both flush the UART, and the flush spins
//! without yielding until the FIFO is empty, which stops this whole task. `is_done` goes high
//! once the DMA has handed over the last byte, and `cancel` stops only the DMA channel, so the
//! FIFO's last bytes go out behind it and the next write lands after them.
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
//! from the central or the phone, so `wartui update-device` always gets in. An `Identify` leaves
//! it where it is and is answered with one `Ready` written straight to UART0 ([`owe_ready`]), so a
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
use esp_hal::dma::DmaTxBuf;
use esp_hal::uart::uhci::{UhciRx, UhciTx};
use wartui_firmware::phase::mark;
use wartui_firmware::reboot;
use wartui_proto::host_owner::{Effect, Input};
use wartui_proto::host_queue::HOST_CHUNK;
use wartui_proto::link::{
    BridgeToHost, HOST_BAUD, HOST_SILENCE_SECS, HostOwner, HostToBridge, LoopPhase,
    decode_host_frame, encode_frame,
};
use wartui_proto::radio_link::Down;

use crate::sd::FileRequest;
use crate::{Shared, now_ms};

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
    pub rx_ring: crate::host_rx::Ring,
    pub tx_buf: DmaTxBuf,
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
        crate::host_rx::read(rx, rx_ring, shared),
        write_host(tx, tx_buf, shared),
        close_on_silence(shared),
        answer_status(shared),
    )
    .await
    .0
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
/// the P4, by queueing a record for a node, by passing a power-cycle or a restart of every node to
/// the carrier, or by telling the fleet planner, which sends what it owes before the next frame is
/// read (`src/fleet.rs`).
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
        // A new connection of the queue's owner: what its last one asked of the card is no
        // one's. A probe's `Identify` while a central or a phone owns the queue returned above.
        HostToBridge::Identify => {
            crate::sd::drop_file_requests(shared);
            shared.announce();
        }
        HostToBridge::GetStatus => shared.status_asked.signal(()),
        HostToBridge::Reset => reboot(),
        HostToBridge::GpsWrite { bytes } => crate::gps::write(shared, bytes),
        HostToBridge::Update(op) => crate::update::take(op, shared),
        HostToBridge::ToNode { slot, id, kind, body } => {
            crate::bus::to_node(shared, *slot, *id, *kind, body);
        }
        HostToBridge::PowerCycle { slot } => crate::carrier::request(shared, *slot),
        HostToBridge::RestartNodes => crate::carrier::request_restart(shared),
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
        HostToBridge::ListSdFiles => crate::sd::request_files(shared, FileRequest::List),
        HostToBridge::ReadSdFile { file, offset, len } => {
            let request = FileRequest::Read { file: *file, offset: *offset, len: *len };
            crate::sd::request_files(shared, request);
        }
        HostToBridge::DeleteSdFile { file } => {
            crate::sd::request_files(shared, FileRequest::Delete { file: *file });
        }
        HostToBridge::Bench { run, load } => crate::bench::set(shared, *run, *load),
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
