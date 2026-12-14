//! The C6's end of the UART link to the P4: what each packet carries up, and what the C6
//! does with what comes down.
//!
//! `wartui_proto::radio_link` has the framing. The link is two futures: the reader polls the
//! receive DMA every [`RX_POLL`], and the writer wakes when [`Shared`]'s `wake` says there may be
//! something to send. The writer loops until it has nothing left before it waits, so a record
//! left held or queued never waits for a new signal. They share [`Link`] through a `RefCell`, with nothing borrowed across an `.await`.
//!
//! **The receive is one DMA transfer for the life of the link**, over a ring of descriptors
//! ([`RX_STREAM_LEN`] bytes in [`RX_CHUNK`]-byte chunks). An idle line or `RX_BUF_LEN` bytes is a
//! UHCI EOF, which closes the descriptor it lands in. Every [`RX_POLL`] the reader takes the
//! closed descriptors and hands each straight back, so DMA keeps landing while the C6 works, and a
//! flash erase holds the CPU but not the DMA. Only a DMA that runs out of descriptors or meets a
//! descriptor error stops; the reader restarts it, which can lose a byte. It is never re-armed
//! between packets, because arming resets the receive channel: a terminator that arrives alone
//! after an idle EOF is lost, and two packets merge and fail their CRC
//! (`docs/c6-ble-host-findings.md`, runs 11 and 12).
//!
//! **The writer polls the DMA on a timer and never calls `wait_for_done` or `wait`.** Both flush
//! the UART, and the flush ends in a spin that does not yield until the transmitter is idle, so a
//! P4 holding CTS as the FIFO empties would stop this task and the reader joined to it. Nothing
//! needs the FIFO drained between packets: the link never turns the line around, and the next
//! write resets only the DMA channel. `firmware/p4-bridge/src/link.rs` has the rest.
//!
//! Records go up through [`Shared`]'s byte ring: the C6's lines, its status, and the Bluetooth
//! host link's messages. A full ring evicts its oldest record, so a stalled link keeps the
//! newest. A central's writes wait for room instead, and leave a reserve for the other records
//! (`src/ble.rs`), woken by `up_freed`, which the writer raises whenever it takes records off the
//! ring.
//!
//! **The host stream goes to a Bluetooth central** (`src/ble.rs`): `Down::HostStart` and
//! `Down::HostBytes` feed the notify ring, `Down::Bonds` gives the C6 the bonds the P4 keeps and
//! whether it admits phones, and the C6's Bluetooth counters ride on each `RadioStatus`. A phone's
//! commands go up as `Up::WardriveEspCommand`, its link as `Up::PhoneLink`, `Down::DropPhone`
//! disconnects it, and `Down::Beacon` says what the WardriveESP beacon says.
//!
//! The C6 sends a hello every [`HELLO_EVERY_MS`] until it hears the P4's. The P4 tells a repeat
//! from a new life by the packet seq, which starts at 0 on every boot
//! (`wartui_proto::split`, `Pair::on_hello`). The hello carries the booted image's digest,
//! which is how the P4 decides to send its bundled image.
//!
//! **An image on trial is confirmed once it has heard the P4's hello and its Bluetooth host has
//! started advertising**, whichever comes second. A C6 update reaches a Bluetooth-only host
//! through Bluetooth, so an image whose Bluetooth never comes up would strand that host: hearing
//! the P4 alone is not the test. Such an image restarts itself after [`TRIAL_ADVERTISE_WAIT`],
//! and its third boot rolls it back to the image before it. A failed confirm leaves the image on trial, and the P4's next hello
//! tries again. `firmware/common/src/ota.rs` has the trial.
//!
//! **An update arrives as [`Kind::Update`] packets** (`wartui_proto::radio_link::update`), which
//! drive [`wartui_proto::ota::Receiver`] over [`wartui_firmware::ota`], as a node's update
//! frames do. Each status goes up in the next packet, ahead of any records. A sector's flash
//! work holds the task, so what the P4 sends meanwhile waits in DMA and the FIFO, then behind
//! RTS; the P4 sends no records while it updates. `Install` on a verified session switches
//! slots and reboots, and the P4 hears the new image's hello.

use core::cell::RefCell;
use core::fmt::{self, Write};

use embassy_futures::join::join3;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Timer};
use esp_hal::Async;
use esp_hal::dma::{DmaRxStreamBuf, DmaTxBuf};
use esp_hal::peripherals::{DMA, UART1};
use esp_hal::time::Instant;
use esp_hal::uart::uhci::{UhciRx, UhciTx};
use wartui_firmware::ota::{Note, Ota};
use wartui_firmware::phase::mark;
use wartui_firmware::reboot;
use wartui_proto::bus::{UpdateState, UpdateStatus};
use wartui_proto::frame_ring::FrameRing;
use wartui_proto::heapless::Vec;
use wartui_proto::link::{LogStr, LoopPhase, QueueId, QueueStat, ShortStr};
use wartui_proto::mac::Mac;
use wartui_proto::ota::Receiver;
use wartui_proto::ota::image::DIGEST_LEN;
use wartui_proto::radio_link::update::{Op, Received, receive};
use wartui_proto::radio_link::{
    BAUD_RATE, BODY_MAX, Chip, Down, HEADER_LEN, HELLO_EVERY_MS, Held, Hello, Kind, LINK_REVISION,
    PAYLOAD_MAX, Packer, Packet, PacketReader, RECORD_MAX, RadioStatus, SeqCheck, SeqNote, Up,
    VerifyError, decode_down, encode_packet, encode_up, records, seal,
};
use wartui_proto::reset::ResetCause;

use crate::bench::Bench;
use crate::ble::Ble;
use crate::config::UP_QUEUE_BYTES;

/// How often a write looks for its end once its wire time has passed;
/// `firmware/p4-bridge/src/link.rs`, `WRITE_POLL`, has why.
const WRITE_POLL: Duration = Duration::from_micros(100);

/// How often a write looks for its end once it has waited twice its wire time;
/// `firmware/p4-bridge/src/link.rs`, `WRITE_POLL_HELD`, has why.
const WRITE_POLL_HELD: Duration = Duration::from_millis(1);

/// How often a C6 that has not heard the P4 looks again, with nothing else to wake it.
const HELLO_EVERY: Duration = Duration::from_millis(HELLO_EVERY_MS);

/// Bytes in the receive stream.
pub const RX_STREAM_LEN: usize = 8192;

/// Bytes in each of the receive stream's descriptors. Each EOF closes a descriptor however few
/// bytes it holds, so the descriptor count, 32, bounds how many packets can land between two
/// polls.
pub const RX_CHUNK: usize = 256;

/// How often the reader looks for closed receive descriptors.
const RX_POLL: Duration = Duration::from_micros(250);

/// The GDMA channel `main.rs` hands UHCI, `DMA_CH0`. The driver does not expose the number.
const RX_DMA_CHANNEL: usize = 0;

/// The least time between two lines telling the P4 the receive DMA restarted.
const RX_RESTART_LOG_EVERY_MS: u64 = 60_000;

/// The ring of encoded [`Up`] records waiting for a packet.
pub type UpQueue = RefCell<FrameRing<UP_QUEUE_BYTES>>;

/// What the link's futures share. They are joined in one task, so nothing here is borrowed
/// across an `.await`.
pub struct Shared {
    up: &'static UpQueue,
    /// Raised by whatever may have given the writer something to send, so a waiting writer
    /// looks again.
    wake: Signal<NoopRawMutex, ()>,
    /// Raised by the writer when it takes records off `up`, for a central's write waiting for
    /// room.
    pub up_freed: Signal<NoopRawMutex, ()>,
    /// The Bluetooth side.
    pub ble: Ble,
    /// The bench's counts (`src/bench.rs`).
    pub bench: Bench,
}

impl Shared {
    /// Nothing queued yet. The ring is static, so it is never on the stack.
    pub fn new(up: &'static UpQueue, ble: Ble) -> Self {
        Self { up, wake: Signal::new(), up_freed: Signal::new(), ble, bench: Bench::new() }
    }

    /// Bytes the ring has free. The writer reads a record whole, so none is pinned.
    pub fn up_room(&self) -> usize {
        UP_QUEUE_BYTES - self.up.borrow().len_bytes()
    }

    /// Queue `msg` for the P4, evicting the ring's oldest records if it is full.
    ///
    /// Out of line, with the encode buffer, to keep both out of the callers' frames.
    #[inline(never)]
    pub fn push(&self, msg: &Up<'_>) {
        let mut record = [0; RECORD_MAX];
        // Only a record longer than any `Up` fails, and the ring counts its own drops.
        if let Ok(len) = encode_up(msg, &mut record) {
            self.up.borrow_mut().push(&record[..len]);
            self.wake.signal(());
        }
    }

    /// Send the P4 a `Log` composed here. Text past a line's length is cut.
    #[inline(never)]
    pub fn log(&self, args: fmt::Arguments<'_>) {
        self.push(&Up::Log { message: text(args) });
    }

    /// Send the P4 an `Error` composed here. Text past a line's length is cut.
    #[inline(never)]
    pub fn error(&self, args: fmt::Arguments<'_>) {
        self.push(&Up::Error { message: text(args) });
    }

    /// Pass on what an update step had to say: a failure as an `Error`, anything else as a
    /// `Log`.
    pub fn note(&self, note: &Note) {
        if matches!(note, Note::Failed(..)) {
            self.error(format_args!("{note}"));
        } else {
            self.log(format_args!("{note}"));
        }
    }
}

/// The update side: the flash, the receiver an image goes through, and where this image
/// stands.
pub struct Updates {
    pub ota: Ota,
    /// Static, since it holds a sector of buffer.
    pub receiver: &'static mut Receiver,
    /// The booted image is on trial until the P4's hello and Bluetooth's first advertisement
    /// confirm it.
    pub trial: bool,
    /// The booted image's digest, for the hello, or zeros when it could not be read.
    pub image: [u8; DIGEST_LEN],
    /// The status to send the P4 in the next packet.
    pub status: Option<UpdateStatus>,
}

/// UART1 through UHCI, and its buffers. All static: a packet is too large for a future's frame.
pub struct Bus<'d> {
    pub rx: UhciRx<'d, Async>,
    pub tx: UhciTx<'d, Async>,
    pub rx_buf: DmaRxStreamBuf,
    pub tx_buf: DmaTxBuf,
    pub reader: &'static mut PacketReader,
    /// Where a packet's body is built, before it is encoded into `tx_buf`.
    pub body: &'static mut [u8; BODY_MAX],
}

/// The link's state.
pub struct Link {
    boot: Instant,
    mac: Mac,
    /// Why this life started, and where the last one stopped, for the hello.
    cause: ResetCause,
    phase: LoopPhase,
    /// This end's seq, +1 per packet sent. From 0 at every boot, which is how the P4 tells a
    /// restart from a repeated hello.
    seq: u32,
    p4_seq: SeqCheck,
    /// The P4's hello has arrived. Until then this end sends only its hello.
    heard_p4: bool,
    /// When this end last sent its hello.
    hello_sent: Option<Instant>,
    /// P4 packets that failed their CRC.
    crc_fail: u32,
    /// P4 packets without the magic.
    bad_magic: u32,
    /// Breaks in the P4's seq.
    seq_gap: u32,
    /// Line errors on this end's UART.
    uart_errors: u32,
    /// Times the receive DMA stopped and was restarted, and when the P4 was last told.
    rx_restarts: u32,
    rx_restarts_said: Option<Instant>,
    /// P4 records that did not decode, and how many of them have been reported.
    undecoded: u32,
    undecoded_said: u32,
    /// A record from the ring that did not fit the last packet. Static, since it holds
    /// up to [`RECORD_MAX`] bytes.
    held: &'static mut Held,
    updates: Updates,
}

impl Link {
    pub fn new(
        boot: Instant,
        mac: Mac,
        cause: ResetCause,
        phase: LoopPhase,
        held: &'static mut Held,
        updates: Updates,
    ) -> Self {
        Self {
            boot,
            mac,
            cause,
            phase,
            seq: 0,
            p4_seq: SeqCheck::new(),
            heard_p4: false,
            hello_sent: None,
            crc_fail: 0,
            bad_magic: 0,
            seq_gap: 0,
            uart_errors: 0,
            rx_restarts: 0,
            rx_restarts_said: None,
            undecoded: 0,
            undecoded_said: 0,
            held,
            updates,
        }
    }

    fn hello(&self) -> Hello {
        Hello {
            link_rev: LINK_REVISION,
            chip: Chip::Esp32C6,
            mac: self.mac,
            fw_version: ShortStr::try_from(env!("CARGO_PKG_VERSION")).unwrap_or_default(),
            reset_cause: self.cause,
            last_phase: self.phase,
            uptime_ms: self.boot.elapsed().as_millis() as u32,
            image: self.updates.image,
        }
    }

    /// Act on what the reader made of a packet from the P4.
    fn take(&mut self, packet: Result<Packet<'_>, VerifyError>, shared: &Shared) {
        let packet = match packet {
            Ok(packet) => packet,
            Err(VerifyError::BadMagic) => {
                self.bad_magic = self.bad_magic.wrapping_add(1);
                return;
            }
            Err(VerifyError::BadCrc) => {
                self.crc_fail = self.crc_fail.wrapping_add(1);
                return;
            }
            // Another core, a bad `len` or an unknown kind, each under a good CRC: no P4
            // built from this tree sends one, and `RadioStatus` has no counter for them.
            Err(VerifyError::OtherCore(_) | VerifyError::BadLen | VerifyError::UnknownKind(_)) => {
                return;
            }
        };
        match self.p4_seq.note(packet.seq) {
            SeqNote::Gap => self.seq_gap = self.seq_gap.wrapping_add(1),
            SeqNote::First | SeqNote::InOrder => {}
        }
        match packet.kind {
            Kind::Hello => {
                if Hello::decode(packet.payload).is_some() {
                    if !self.heard_p4 {
                        // The last life's panic is queued, and the P4 is there to read it.
                        crate::last_panic::clear();
                    }
                    self.heard_p4 = true;
                    // What queued behind the hello exchange can go now.
                    shared.wake.signal(());
                    self.confirm(shared);
                }
            }
            Kind::Messages => {
                mark(LoopPhase::Command);
                for record in records(packet.payload) {
                    self.act(record, shared);
                }
            }
            Kind::Update => {
                mark(LoopPhase::Command);
                if let Some(op) = Op::decode(packet.payload) {
                    self.update(op, shared);
                }
            }
        }
        mark(LoopPhase::RadioLink);
        // Once per change, so a P4 sending garbage costs one line per packet at most.
        if self.undecoded != self.undecoded_said {
            self.undecoded_said = self.undecoded;
            shared.error(format_args!("a P4 command did not decode"));
        }
    }

    /// Count a restart of the receive DMA. The P4 hears of the first, then of the count at most
    /// once every [`RX_RESTART_LOG_EVERY_MS`].
    fn note_rx_restart(&mut self, shared: &Shared) {
        self.rx_restarts = self.rx_restarts.wrapping_add(1);
        let due = self
            .rx_restarts_said
            .is_none_or(|said| said.elapsed().as_millis() >= RX_RESTART_LOG_EVERY_MS);
        if due {
            self.rx_restarts_said = Some(Instant::now());
            shared.log(format_args!(
                "receive DMA stopped and restarted, {} times since boot",
                self.rx_restarts
            ));
        }
    }

    /// End this image's trial, if it is on one, once the P4's hello has arrived and Bluetooth
    /// advertises. A failure leaves it on trial, and the P4's next hello tries again.
    fn confirm(&mut self, shared: &Shared) {
        if !self.updates.trial || !self.heard_p4 || !shared.ble.advertising() {
            return;
        }
        match self.updates.ota.confirm() {
            Ok(()) => {
                self.updates.trial = false;
                shared.log(format_args!("image confirmed by the P4's hello and Bluetooth"));
            }
            Err(err) => shared.error(format_args!("could not confirm the image: {err}")),
        }
    }

    /// Hand an update op to the receiver, keeping its status for the next packet.
    ///
    /// A `begin` is refused while this image is on trial, and on a table without a `trial`
    /// sector or a second app slot, as a node refuses one ([`receive`]).
    fn update(&mut self, op: Op<'_>, shared: &Shared) {
        let updates = &mut self.updates;
        let received =
            receive(&mut *updates.receiver, op, updates.ota.slot().as_mut(), updates.trial);
        let status = match received {
            Received::Status(status) => status,
            Received::Install(session) => self.install(session, shared),
        };
        if status.is_some() {
            self.updates.status = status;
            shared.wake.signal(());
        }
    }

    /// Switch to the verified image and reboot into it. Returns only when the session is
    /// not verified, or the switch failed, with the status to send.
    fn install(&mut self, session: u8, shared: &Shared) -> Option<UpdateStatus> {
        let receiver = &mut *self.updates.receiver;
        if !receiver.is_verified() || receiver.status().session != session {
            return Some(receiver.status());
        }
        match self.updates.ota.install() {
            // The notes cannot reach the P4 before the reboot; the new image's hello says
            // the rest.
            Ok(_) => reboot(),
            Err(err) => {
                shared.error(format_args!("could not switch to the new image: {err}"));
                receiver.reset();
                Some(UpdateStatus { session, state: UpdateState::FlashError, next_offset: 0 })
            }
        }
    }

    /// Carry out one record from the P4.
    fn act(&mut self, record: &[u8], shared: &Shared) {
        let Ok(down) = decode_down(record) else {
            self.undecoded = self.undecoded.wrapping_add(1);
            return;
        };
        match down {
            Down::GetRadioStatus => shared.push(&Up::RadioStatus(self.status(shared))),
            Down::HostStart { at } => crate::ble::host_start(shared, at),
            Down::HostBytes { .. } if shared.bench.discards() => {}
            Down::HostBytes { at, bytes } => crate::ble::host_bytes(shared, at, bytes),
            Down::Bonds { bonds, window_ms, wardrive_esp } => {
                crate::ble::take_bonds(shared, bonds, window_ms, wardrive_esp);
            }
            Down::DropPhone => crate::ble::drop_phone_asked(shared),
            Down::Beacon(beacon) => crate::ble::take_beacon(shared, beacon),
        }
    }

    /// The counters the P4 folds into the host's `Status`.
    fn status(&self, shared: &Shared) -> RadioStatus {
        let up = shared.up.borrow();
        let mut queues = Vec::new();
        let _ = queues.push(QueueStat {
            queue: QueueId::RadioUp,
            capacity: UP_QUEUE_BYTES as u32,
            high_water: up.high_water() as u32,
            dropped: up.dropped(),
        });
        RadioStatus {
            queues,
            crc_fail: self.crc_fail,
            bad_magic: self.bad_magic,
            seq_gap: self.seq_gap,
            uart_errors: self.uart_errors,
            ble: crate::ble::counters(shared),
        }
    }

    /// Build the next packet to the P4 in `body` and return its length, or `None` when there
    /// is nothing to send.
    fn prepare(&mut self, body: &mut [u8; BODY_MAX], shared: &Shared) -> Option<usize> {
        let payload = &mut body[HEADER_LEN..HEADER_LEN + PAYLOAD_MAX];
        let (kind, len) = self.fill(payload, shared)?;
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1);
        Some(seal(body, kind, seq, len))
    }

    /// Fill a payload: the hello, when one is due and the P4's has not arrived, then the update
    /// status, then as many queued records as fit.
    fn fill(&mut self, payload: &mut [u8], shared: &Shared) -> Option<(Kind, usize)> {
        if !self.heard_p4 {
            let due =
                self.hello_sent.is_none_or(|sent| sent.elapsed().as_millis() >= HELLO_EVERY_MS);
            if !due {
                return None;
            }
            self.hello_sent = Some(Instant::now());
            return Some((Kind::Hello, self.hello().encode(payload)));
        }
        if let Some(status) = self.updates.status.take() {
            return Some((Kind::Update, Op::Status(status).encode(payload)));
        }
        let mut packer = Packer::new(payload);
        let mut up = shared.up.borrow_mut();
        let queued = up.len_bytes();
        self.held.pack(&mut packer, |out| up.read(out).0);
        if up.len_bytes() < queued {
            shared.up_freed.signal(());
        }
        (!packer.is_empty()).then(|| (Kind::Messages, packer.len()))
    }
}

/// Run the link forever: the reader, the writer, and the confirm that waits on Bluetooth.
pub async fn link_loop(bus: Bus<'_>, link: &RefCell<Link>, shared: &Shared) -> ! {
    let Bus { rx, tx, rx_buf, tx_buf, reader, body } = bus;
    join3(
        read_packets(rx, rx_buf, reader, link, shared),
        write_packets(tx, tx_buf, body, link, shared),
        confirm_on_advertising(link, shared),
    )
    .await
    .0
}

/// How long an image on trial waits for its Bluetooth host to advertise before it restarts.
/// Advertising starts within a few seconds of boot (`BONDS_WAIT` is the longest step), so this
/// is far past a healthy start.
const TRIAL_ADVERTISE_WAIT: Duration = Duration::from_secs(30);

/// Try the trial's confirm when Bluetooth first advertises, for a P4 hello that came before it.
///
/// An image on trial whose Bluetooth has not advertised by [`TRIAL_ADVERTISE_WAIT`] restarts
/// itself. It still says hello, so the P4 never resets it, and without this it would sit on trial
/// until the P4 restarted three times. Each restart spends a trial boot, so a third rolls it back.
async fn confirm_on_advertising(link: &RefCell<Link>, shared: &Shared) -> ! {
    let waited = select(shared.ble.advertising_started.wait(), Timer::after(TRIAL_ADVERTISE_WAIT));
    if let Either::Second(()) = waited.await
        && link.borrow().updates.trial
        && !shared.ble.advertising()
    {
        shared.error(format_args!("Bluetooth did not start on this image's trial; restarting"));
        // Give the writer a moment to send the line before the reset drops it.
        Timer::after(Duration::from_millis(200)).await;
        reboot();
    }
    link.borrow_mut().confirm(shared);
    loop {
        shared.ble.advertising_started.wait().await;
        link.borrow_mut().confirm(shared);
    }
}

/// Read forever: arm the receive once, then every [`RX_POLL`] hand the link what has landed.
async fn read_packets(
    rx: UhciRx<'_, Async>,
    buf: DmaRxStreamBuf,
    reader: &'static mut PacketReader,
    link: &RefCell<Link>,
    shared: &Shared,
) -> ! {
    let mut stream = rx.read(buf).map_err(|(err, ..)| err).expect("arm the UART receive");
    loop {
        let stopped = rx_dma_stopped();
        let mut found = false;
        loop {
            // Up to the next EOF, so a descriptor an EOF closed empty is handed back too.
            let (bytes, eof) = stream.peek_until_eof();
            if bytes.is_empty() && !eof {
                break;
            }
            if !found {
                found = true;
                mark(LoopPhase::RadioLink);
            }
            let len = bytes.len();
            for &byte in bytes {
                if let Some(packet) = reader.push(byte) {
                    link.borrow_mut().take(packet, shared);
                }
            }
            stream.consume(len);
        }
        if take_line_errors() {
            let mut link = link.borrow_mut();
            link.uart_errors = link.uart_errors.wrapping_add(1);
        }
        // This poll is the C6's steady wake, so the repeats of the Bluetooth state, the credit,
        // a new bond and the C6's health ride on it. Before the P4's hello the writer sends only
        // the hello, and repeats would only queue, evicting the last life's panic line.
        if link.borrow().heard_p4 {
            crate::ble::repeat_state(shared);
            crate::ble::repeat_credit(shared);
            crate::ble::repeat_bond(shared);
            crate::ble::repeat_health(shared);
            crate::bench::say(shared);
        }
        // The stop bit is read before the drain: a stopped DMA lands nothing more, so the drain
        // took everything, and a restart, which resets every descriptor, loses only what is in
        // flight.
        if stopped {
            let (rx, buf) = stream.cancel();
            stream = rx.read(buf).map_err(|(err, ..)| err).expect("restart the UART receive");
            link.borrow_mut().note_rx_restart(shared);
        }
        Timer::after(RX_POLL).await;
    }
}

/// Whether the receive DMA has stopped, for want of a descriptor or on a descriptor error;
/// either way a restart recovers it. Read from the channel's raw interrupt bits, which only
/// arming a transfer clears: nothing here awaits the DMA's future, and the interrupt handler
/// only wakes.
fn rx_dma_stopped() -> bool {
    let raw = DMA::regs().in_int_ch(RX_DMA_CHANNEL).raw().read();
    raw.in_dscr_empty().bit_is_set() || raw.in_dscr_err().bit_is_set()
}

/// Whether UART1 has seen a line error since the last call, as `UartRx::check_for_errors`
/// reads them; the running transfer holds the `UartRx`. Clears only the bits it read: UHCI's
/// DMA path uses no UART interrupts and nothing here awaits a UART future, so nothing else
/// depends on them. Resets the RX FIFO after an overflow, as `UartRx::check_for_errors` does.
fn take_line_errors() -> bool {
    let uart = UART1::regs();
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

/// Write forever: every packet the link has to send, then wait for a reason to look again.
async fn write_packets(
    mut tx: UhciTx<'_, Async>,
    mut buf: DmaTxBuf,
    body: &'static mut [u8; BODY_MAX],
    link: &RefCell<Link>,
    shared: &Shared,
) -> ! {
    loop {
        let prepared = link.borrow_mut().prepare(body, shared);
        let Some(len) = prepared else {
            // Its next hello is due with or without a signal.
            if !link.borrow().heard_p4 {
                select(shared.wake.wait(), Timer::after(HELLO_EVERY)).await;
            } else {
                shared.wake.wait().await;
            }
            continue;
        };
        let wire = encode_packet(&body[..len], buf.as_mut_slice());
        buf.set_length(wire);
        mark(LoopPhase::RadioLink);
        let write = tx.write(buf).map_err(|(err, ..)| err).expect("start a UART write");
        // Ten bits a byte: 8N1.
        let wire_time = Duration::from_micros(wire as u64 * 10 * 1_000_000 / BAUD_RATE as u64);
        Timer::after(wire_time).await;
        let mut waited = wire_time;
        // Neither call reports a DMA error, so `uart_errors` holds only what the reader finds.
        while !write.is_done() {
            let poll = if waited < wire_time * 2 { WRITE_POLL } else { WRITE_POLL_HELD };
            Timer::after(poll).await;
            waited += poll;
        }
        (tx, buf) = write.cancel();
    }
}

/// `args` as a line, cut at a line's length.
fn text(args: fmt::Arguments<'_>) -> LogStr {
    let mut message = LogStr::new();
    let _ = message.write_fmt(args);
    message
}
