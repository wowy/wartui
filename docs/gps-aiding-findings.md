# GPS aiding: the receiver's database saved and replayed

Measured on 2026-12-06 and 2026-12-07 on Linux (Fedora, kernel 7.3.7), against the carrier-14
P4 bridge `9D:6C` with a SparkFun MAX-M10S (u-blox M10) on its I2C. A SparkFun NEO-M9N
(SPG 4.04) on the computer's USB was probed too. Both antennas sat at a window. The host was
built from `43719e88`.

The questions were:
- whether both receivers dump their navigation database (`UBX-MGA-DBD`) and take it back;
- whether the dump fits what the bridge carries (`GpsWrite`, 256 bytes) and what the host's
  demux reassembles (512-byte payloads);
- how much a replay shortens the first fix after a cold start.

## Both receivers dump and take back their own database

`wartui gps-cold-start --dump` ran on the M10. A throwaway pyserial script sent the same frames
to the M9N over USB.

| Receiver | Frames | Bytes | Largest frame | Dump took | Replayed, accepted |
| --- | --- | --- | --- | --- | --- |
| MAX-M10S, over the bridge | 51 | 3,712 | 136 B | 0.14 s | 51 of 51 |
| NEO-M9N, over USB | 211 | 15,464 | 172 B | 0.08 s | 211 of 211 |

- **Every DBD message is acknowledged.** Once `CFG-NAVSPG-ACKAIDING` is on, each one draws an
  `MGA-ACK`, so a replay can be paced by acks.
- **The frames fit.** No frame came near the 256-byte write or the 512-byte payload cap. The
  M10's replay went in 35 writes of at most 160 bytes, and the bridge reported no refused write.
- **A database replays only into the receiver type that dumped it.** The M9N refused all 51 of
  the M10's frames, with infoCode 255, while it accepted `MGA-INI-TIME_UTC` and
  `MGA-INI-POS_LLH`. With the time and position alone, and its signals at 13–20 dB-Hz, it held
  no fix for 10 minutes.
- **The M9N's slow locks are its antenna.** Its chip antenna heard GPS alone, at 13–20 dB-Hz,
  with every constellation enabled and the antenna reported OK. It was not used for the timing
  below.

## A replay cuts the first fix to a minute

The run is `wartui gps-cold-start`, then at once `wartui run --gps bridge` with
`[gps] wait-for-fix = true`, stopped 10 s after `gps fix held`. The column is that line's
`waited_s`. An unaided run adds `--no-gps-aid`. The aided runs replay a database the first run
dumped 90 s into its fix, and the pairs alternate.

| Round | Aided | Saved age | Unaided |
| --- | --- | --- | --- |
| 1 | 109 s | 68 s | 433 s |
| 2 | 61 s | 645 s | 353 s |
| 3 | 56 s | 1,095 s | no fix in 660 s |

- **Every replay was whole:** `gps aiding sent sent=60 acked=60 refused=0 position=true time=true`.
  The 60 messages are the time, the position and 58 database frames.
- **The sky was weak.** The `gps searching` lines show 7 to 10 satellites in view, a best
  signal of 23–28 dB-Hz and none at 30 or over. Unaided, the receiver has to decode each
  satellite's ephemeris from that signal; aided, it only has to track it.
- **Not measured:** a replay after more than 4 hours off, when the saved orbits have expired and
  only the almanac, time and position help. No real power cut was measured either, since the
  board's backup cell would keep the database through one.

## On the Pager

On 2026-12-07 the bridge moved to the Pager's USB-A port, and `wartui-pager` ran on it, built for
`mipsel-unknown-linux-musl`. The procedure was the same, but the capture was started from the
Pager's Home screen. `wartui run` cannot start on the Pager: rustix's `tcsetattr` fails there with
`Not a tty`. `pineapd`'s GPS was turned off for the runs and turned back on after.

- **It saves and replays like the computer.** The first capture held its fix 2 s in and dumped
  59 frames 90 s later, to `/root/.local/state/wartui/gps-aid/`. After `gps-cold-start`, the next
  capture held its fix 6 s after it began. Its replay sent 61 of 61 messages, including the time.
  The receiver had been cold for a minute or more before the capture began, so 6 s is not a
  clean time to first fix.
- **Busybox's ntpd leaves the kernel reporting `TIME_ERROR`.** The Pager's ntpd, synced to the
  OpenWrt pool, held the clock within the second, yet `adjtimex` read state 5, status `0x41`
  (`STA_PLL | STA_UNSYNC`), and maxerror at its 16 s ceiling. Busybox's ntpd disciplines the clock
  but never refreshes the kernel's error estimate, so the kernel marks the clock unsynchronized.
  The first replay therefore went without the time. `clock::disciplined` now also takes
  `STA_PLL` as synchronized, and the next replay sent it. The computer, on chrony, read state 0
  and a maxerror of 0.14 s.
