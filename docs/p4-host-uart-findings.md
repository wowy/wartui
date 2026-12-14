# P4 host link over the Type-C — what UART0 through the CH343 carries

Measured on 2026-11-05 on Linux, on a Waveshare ESP32-P4-WIFI6: an ESP32-P4 rev v3.2 (`1A:D1`)
and its C6 (`96:C4`). The board's Type-C reaches a CH343 (`1a86:55d3`, USB full speed), which is
wired to the P4's UART0 on GPIO37 (TX) and GPIO38 (RX). The bench answered three questions:
- Can the host link run there, and at what rate?
- Does the C6 link hold up on its FIFO once the P4's single UHCI moves to UART0?
- Does opening the port reset the board?

The harnesses were throwaway builds on top of `8b0fa13`, never merged.

## The setup

- UART0 through UHCI0 and `DMA_CH0`, no flow control. Two 4032-byte receive buffers, read the
  way `src/link.rs` reads the C6 link. Transmit packed frames into 4096-byte DMA writes. The C6
  was held in reset.
- The test frames carried a sequence number and a CRC-32, with payloads cycling through 40, 300,
  1000 and 1500 bytes.
- The host opened the port as wartui does: `serialport`, `FlowControl::None`, DTR and RTS never
  touched.
- Each rate ran 120 s of load both ways, then 120 s more with a flash op every 3 s. A flash op
  was a 4 KiB sector erase and write in the inactive app slot.

## 4 Mbaud is the fastest rate that stayed clean

| Rate (P4 actual) | host→P4 KB/s | P4→host KB/s | Errors without flash ops |
| --- | --- | --- | --- |
| 2 M (2,000,000) | 201.5 | 197.0 | all counters 0 |
| 3 M (3,004,694) | 299.7 | 293.3 | all counters 0 |
| 4 M (4,000,000) | 385.9 | 388.3 | all counters 0 |
| 5 M | — | — | the CH343 carries nothing |
| 6 M (5,981,308) | 444.9 | 574.4 | host→P4: 11 frames lost in 8 gaps, 9 FIFO overflows |

The CH343 carried nothing at 4.5, 4.8, 5.0 or 5.2 Mbaud: nothing reached the host, and host
writes stalled. The kernel reported each of those rates as accepted.

At 6 M the CH343 delivers in bursts with gaps between them. Each gap ends a UHCI read on an idle
line: 132,035 reads in 120 s, against 17,164 at 4 M. Before the next read is armed, the
128-byte FIFO overflows; it lasts about 213 µs at that rate.

The P4 measured the bytes the host sent nonstop on its own clock: about 1.99 M at 2 M, 2.96 M at
3 M and 3.81 M at 4 M. Above 2 M the CH343 delivers less than line rate. This measurement cannot
say whether it runs slow or leaves gaps between USB packets.

## The P4's own flash work loses host→P4 bytes

A flash erase and write took about 39 ms, and 44 ms at worst. Interrupts stay off for that
long, so the reader cannot arm its next DMA buffer. The armed 4032 bytes last about 10 ms at
4 M, and then the FIFO overflows. At every rate, 39 of the 40 ops lost host→P4 frames: about 11
per op at 2 M and 21 at 4 M. P4→host lost nothing; it paused.

## The C6 link held on its FIFO

The P4 read UART1 through esp-hal's async `UartRx` and `UartTx` instead of UHCI. Pins, 4 Mbaud,
the 64-byte FIFO threshold and the 96-byte RTS threshold were unchanged, and so was the C6's
firmware. The load was two C5 nodes on the burst-test build, in a 10-minute `wartui run`:

| | |
| --- | --- |
| C6→P4 bytes | 11,531,802 in 717,832 reads, longest 89 bytes |
| UART overflow, frame, parity and glitch errors | 0 |
| CRC, magic and UART errors, both ends | 0 |
| Longest P4 stall | 963 µs |
| C6 `radio-up` queue | 93% at its peak, 0 dropped |

No read reached the RTS threshold, so flow control probably never engaged. The load averaged
17.7 KB/s, and the busiest 10 s averaged 23.7 KB/s. This was real ESP-NOW burst traffic, not
filler run flat out, so it does not show how fast the FIFO path can go. The C6 also took a
570 KB image over the FIFO path at boot, with no link errors.

## Opening the port does not reset the board

The host opened and closed the CH343 20 times. The P4's uptime rose by about 1,004 ms per
1.005 s cycle and never fell.

## The bootloader talks on UART0

Every boot, the ROM banner and the second-stage bootloader's log go out at 115200 baud: about
250 ms of text, partition table included. A host listening at the link's rate reads it as
garbage.

## A Pi 5 host corrupts long bursts unless a hub sits between them

Measured on 2026-11-09 on a HackberryPi CM5 (Raspberry Pi OS, kernel `6.18.60+rpt-rpi-2712`,
kernel `cdc_acm`, the CH343 enumerated at full speed straight on an RP1 xHCI root port) against the
10-node carrier and the production bridge firmware, after a drive whose footer reached
`garbled 2,885` in 74 minutes with no node frame lost. A Raspberry Pi 5 (1 GB) then ran the same
test on each kind of port and showed the same fault on both: the same rate, the same frame lengths,
and the same damage shape. The same hub cured it there too.

| Host | Path | Run | Status bursts | Undecodable frames |
| --- | --- | --- | --- | --- |
| CM5 | straight into the Pi | 3 min, `sniff` | 30 | 111 |
| Pi 5 (1 GB) | straight into a USB 3.0 (blue) port | 5 min 39 s, `sniff` | 54 | 264 |
| Pi 5 (1 GB) | straight into a USB 2.0 (black) port | 3 min 35 s, `sniff` | 34 | 167 |
| Mac | straight into the Mac | 3 min, `sniff` | 37 | 0 |
| CM5 | through an unpowered USB 2.0 hub | 3 min 42 s, `sniff` | 45 | 0 |
| Pi 5 (1 GB) | through the same hub | 2 min 11 s, `sniff` | 27 | 0 |

What the hex dumps of the 111 showed, and the Pi 5's 264 and 167 repeated
(`RUST_LOG=wartui_bridge=debug` logs each `undecodable frame` with its bytes since this bench):

- Only long bursts were hit: the 512-byte `Gps` batches at 1 Hz and the ~1.3 KB `Log` burst every
  5 s. The node frames on the bench and the drive were short, 27-byte heartbeats and sighting
  batches averaging 36 bytes and never over 287, and about 29,000 of them came through intact with
  the bridge's counters showing nothing dropped. That is the drive's doing, not an immunity: a
  moving node rarely fills a batch, but a `Sightings` body runs to 1,024 bytes
  (`bus::SIGHTING_BATCH_MAX`), and a dense area's dozen access points with real SSIDs make a 300 to
  600 byte frame, the size band in which half the GPS batches failed. A sighting frame that fails
  this way is a lost batch (`batch_gap`), since the P4 acknowledged it to the node. The 74-minute
  drive lost 4 batches; a lost frame leaves no length behind, so whether those were its few longer
  ones is not known.
- Nothing was lost. Every garbled GPS frame had exactly the length a full batch encodes to (521
  bytes, 457 for the shorter second batch of an epoch) and its COBS code byte at offset 255 in
  place.
- A stretch of 29 to 55 bytes starting on a 64-byte boundary near the frame's start (offset 0, 64
  or 128) held a copy of the bytes from about 330 bytes later in the same burst, which were also
  present at their own place. So a short USB packet near the start of a burst was delivered with a
  later packet's payload. Hit at offset 0 the frame fails COBS, having lost its leading code byte;
  hit later it fails the CRC. When the copied bytes carried a later frame's `0x00`, one frame
  became two garbled chunks, which is why the log burst produced them in pairs.

A high-speed hub's transaction translator does the full-speed splitting instead of the RP1, and
the xHCI then sees ordinary high-speed bulk packets. The firmware needs no change: a shorter
`GPS_FRAME`, a capped DMA chunk or a lower `HOST_BAUD` would have been workarounds for the Pi's
path, and the hub removes the fault instead. Plugging the hub in hot rebooted the HackberryPi, so
plug it in before boot or with the Pi off.

Not measured: whether the fault is the RP1 silicon or the kernel's xHCI short-packet handling,
whether a powered hub or another kernel behaves differently, and whether a Pi 4 does the same.

## A Mac host behind a dock's hub chain stalls an image send

Measured on 2026-11-21 on a MacBook Pro (`Mac15,10`, macOS 27.2.1, Apple's CDC ACM driver, the
CH343 at full speed) against bridge `D0:1C` on the 10-node carrier, ten nodes idling, scan
stopped. Each send was `wartui flash-bridge --link usb` with a 1.0 MB image, alternating two
images that differ in one log string. A clean send takes about 20 s, 10 s of it sending.

| Path from the Mac | Hubs | Sends | Installed | Stalled |
| --- | --- | --- | --- | --- |
| A dock's hub (`1d5c:5801`), then two 4-port hubs (`0bda:5483`) | 3 | 11 | 3 | 8 |
| One USB 2.0 hub (`1a40:0101`) on a Mac port | 1 | 10 | 10 | 0 |
| Straight into a Mac port | 0 | 14 | 14 | 0 |

The dock's last hub also carried a high-speed HID, and its sibling a keyboard, a trackpad, an
audio device and two more hubs.

What a stall is:

- The host's writes to the port stop draining, between 6% and 69% of the image. The writer
  thread sits in `write(2)`.
- Only host→bridge stops. With the reader left running, the bridge's 5 s log bursts kept
  arriving for 10 s into two stalls.
- The bridge is unharmed: its uptime runs on, it keeps its image, and it answers the next host
  that opens the port.
- The kernel logs nothing when the writes stop, at `debug`, from its USB, serial or ACM
  drivers. At a close that got through, it aborted 14 pending requests on the bulk OUT endpoint
  and a `SET_CONTROL_LINE_STATE` request returned aborted.
- The log burst is not the trigger. In one stall the progress stopped about 2 s before the next
  burst, with only the short per-sector statuses going toward the host.

What the host does at a stall:

| Host | Stalls | What happened |
| --- | --- | --- |
| Joining its port threads | 6 | No error printed, and no process exited on its own. Three left within seconds of `TERM`. Three sat in `ps` state `E` through `TERM`, two of them through `KILL`, holding the port until the data cable was replugged |
| Leaving them behind after 2 s | 2 | The error printed about 12 s after the writes stopped, then the held port's line. One process exited on its own with the port free for the next command; the other sat in state `E` until the replug |

Replugging the bridge's USB data cable frees a held port at once, and the bridge stays up
through it. Over Bluetooth the same board took seven of seven images that day.

Not measured: which of the dock's hubs does it, whether the other devices on them matter, and
whether a Linux host stalls on the same path.

## Re-arming each read loses host frames

Measured on 2026-11-30 with a P4 build that counted the host frames it decoded. The host pulled
files off the microSD card with `ReadSdFile` frames over UART0, at 4 Mbaud.

| Run | Frames the host sent | Frames the P4 decoded | `host_uart_errors` |
| --- | --- | --- | --- |
| Counting build | 4,520 | 4,518 | 0 |

- Earlier pulls lost up to three short frames in a row. The host had written them back to back
  while the P4's one core was busy, its SD card task sending data.
- No line error was counted, so the UART's FIFO did not overflow.
- The receive was two DMA buffers, each read ending at 4,032 bytes or on an idle line and the next armed
  with `UhciRx::read`. Arming runs esp-hal 1.2.2's `ChannelRx::do_prepare`, which resets the
  receive channel. Frames that arrive between one read's end and the next arm are lost.
- Run 13 of [`c6-ble-host-findings.md`](c6-ble-host-findings.md) lost no frame on the same
  receive. Its host sent one frame at a time and waited for each answer.

The fix receives through one transfer over a ring of descriptors, never re-armed between frames
(`firmware/p4-bridge/src/host_rx.rs`).

## esp-hal's stream buffer loses its place on cached SRAM

Measured on 2026-12-01 on 9D:6C, with a diagnostic build of the one-transfer receive over esp-hal
1.2.2's `DmaRxStreamBuf`: 128 descriptors of 256 bytes. The receive stopped for good after about
88,000 descriptor closes. Snapshot at its death:

| What | Value |
| --- | --- |
| Reader's descriptor | 109, flags `0x80000100`: the DMA's, empty |
| Descriptors 110 and 111 | flags `0x4000e100`: closed by the DMA, EOF, 14 bytes each |
| Descriptor the DMA last fetched (`in_dscr_bf0`), one past the one it fills | 115 |
| Stop bits (no descriptor, descriptor error, error EOF) | none |
| UART0's RX FIFO | empty |

- The DMA ran on past the reader, which waited on a descriptor marked the DMA's.
- `DmaRxStreamBufView::consume` invalidates the descriptor array, edits the consumed descriptor
  and its predecessor's `next`, then writes the array back. The P4's internal RAM is cached, and
  four 16-byte descriptors share a 64-byte line, so a descriptor the DMA closes inside that window
  is written back as its stale DMA-owned copy.
- The C6 reads its end of the radio link through the same buffer and has no data cache.

The fix keeps its own ring, which the CPU reaches only through HP L2MEM's non-cacheable alias, one
word at a time, while the DMA keeps the cached addresses (`firmware/p4-bridge/src/host_rx.rs`).

Bench after the fix, on 2026-12-01 on 9D:6C, with the ring and `wartui sd files` built together
and counters on both ends: 25 pulls of the whole card, 1.5 GB over 1 h 11 m.

| What | Before (re-armed reads) | After (the ring) |
| --- | --- | --- |
| `ReadSdFile` sent, decoded, served | 4,520, 4,518, 4,518 | 101,453, 101,453, 101,453 |
| Receive restarts | — | 0 |
| `host_uart_errors` | 0 | 0 |
| Pull rate | 374–378 KB/s | 376–378 KB/s |

A `flash-bridge` update received by the ring finished in 28 s, building and the C6's update
included, with no receive restart. The host logs no resent update chunks, so this run does not
show whether host→P4 bytes still drop during the P4's own flash writes.

## esp-hal's uncached RAM holds the ring

Measured on 2026-12-13 on the 10-node device E6:A0, issue #645. esp-hal 1.3.0's
`#[ram(unstable(uncached))]` places a static in the same non-cacheable alias the ring computed for
itself. From its sources and the built image:

| Question | Answer |
| --- | --- |
| The same alias? | Yes: RAM's address plus `0x4000_0000`. The ring links at `0x8FF4_0000`, 34,816 bytes |
| A cache line between the DMA and the reader? | None. The linker script reserves the RAM under the section in whole 64-byte lines, and start-up zeroes it through the alias |
| The same alignment? | Only by placement. The section is 4-byte aligned and starts at RAM's origin, so the ring, its only static, starts a line. The firmware asserts that at boot |
| `unsafe` sites removed | Two, `Ring::load` and `Ring::store`. The `DmaRxBuffer` impl stays, and `cache::map` is PSRAM, which the attribute does not reach |

The same host binary ran the same steps against each build. The benched 3.0.8 is this change on
3.0.7. It ships in 3.1.1, whose other changes these runs did not carry.

| Step | 3.0.7, alias by hand | 3.0.8, the attribute |
| --- | --- | --- |
| `run` over USB, 10 min, ten nodes | 2,731 frames, 0 dropped, 0 `host_uart_errors` | 2,747 frames, 0 dropped, 0 `host_uart_errors` |
| `sd files pull --all`, twice | 244.7 MB at 386 KB/s, 0 `host_uart_errors` | 247.7 MB at 386 KB/s, 0 `host_uart_errors` |
| `run --link bluetooth`, 10 min, ten nodes | 2,659 frames, 0 dropped, 0 `resynced_bytes` | 2,646 frames, 0 dropped, 0 `resynced_bytes` |
| `update-device` received by this build | installed | installed |

- The 38 log files closed before either bench read back byte for byte the same on both builds.
- No receive restarted on either build.
- The room was quiet, so the captures loaded the link lightly. The pulls are what loaded the
  receive ring, with `ReadSdFile` requests.

The ring gets no cache maintenance at boot, so a line the last image left dirty over it would be
evicted onto what the DMA wrote. A throwaway build checked whether a reset leaves one. It wrote
all 8,704 of the ring's words through their cached address and reset at once. The next boot wrote
the cache back over that range and counted the words that reached the ring:

| Before the write-back | Boots read | Words that reached the ring |
| --- | --- | --- |
| A software reset | 4 | 0 |
| An RTC watchdog reset | 2 | 0 |
| No reset, the control on every boot | 6 | 8,704 |

So neither reset keeps a dirty line.

Not measured: a nearly full ring, and so the DMA's resume on a relinked tail.
