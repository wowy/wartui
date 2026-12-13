# Gzip on zlib-rs against miniz_oxide — bench on three hosts

Measured on 2026-12-12. wartui gzips every export and upload part through `flate2`, whose default
backend is `miniz_oxide` (`crates/wartui-app/src/export/parts.rs`). The question was what its
`zlib-rs` feature would save, on zlib-rs 0.6.8, the version in `Cargo.lock`, and on 0.6.9.

**zlib-rs compresses real rows in about half the CPU time or less on every host, which takes 11 to
21% off a whole export. 0.6.9 is within 2% of 0.6.8 at the level wartui uses.**

| Host | Processor | System |
| --- | --- | --- |
| Computer | Ryzen 9 9950X | Fedora, Linux 7.3 |
| Pi 4 | Cortex-A72, 1.5 GHz | Debian 13, Linux 6.18 |
| Pager | MIPS 24KEc, 580 MHz | Firmware on Linux 6.6.86, musl |

## Method

- flate2 1.1.11 throughout, over miniz_oxide 0.9.1, zlib-rs 0.6.8 or zlib-rs 0.6.9, on the default
  release profile. The Pager's build is the one in `crates/wartui/README.md` § "Building for 32-bit
  MIPS", on nightly-2026-12-01. The Pi's was cross-built with Zig.
- **Compression alone** feeds a CSV held in memory to `GzEncoder` in 64 KiB writes, as an export
  does, and counts the output. **A whole export** is `wartui_app::export::wigle_csv`, which
  `wartui export` calls, at wartui `fe78d532`.
- Times are medians of process CPU time, with the backends interleaved. The computer and the Pi ran
  pinned to one core. The Pi stayed under 53 °C and did not throttle.
- The input is three real captures. Two are exports of 2.3 MB and 1.2 MB of CSV. The third is a
  drive of 143,789 sightings, copied into a file on the current schema: 65,457 rows, 6.7 MB of CSV.
- Every output decoded to its input. Each backend wrote the same bytes on every host, and 0.6.8 and
  0.6.9 wrote the same bytes as each other. Every export of a capture held the same CSV.

## Compression alone, at level 6

Level 6 is `Compression::default()`, the one wartui uses. This is the 6.7 MB drive, five runs each.

| Host | miniz_oxide | zlib-rs 0.6.8 | zlib-rs 0.6.9 | 0.6.9 against miniz_oxide |
| --- | --- | --- | --- | --- |
| Computer | 0.124 s | 0.050 s | 0.049 s | 2.5× as fast |
| Pi 4 | 0.837 s | 0.357 s | 0.353 s | 2.4× as fast |
| Pager | 10.03 s | 5.09 s | 5.07 s | 2.0× as fast |

The file is 1,377,625 bytes from miniz_oxide and 1,387,797 from zlib-rs, 0.7% larger. On the two
smaller exports it is 1.7% and 0.1% larger.

## A whole export

The same drive, five runs each, in CPU time.

| Host | miniz_oxide | zlib-rs 0.6.8 | zlib-rs 0.6.9 | Saved by 0.6.9 |
| --- | --- | --- | --- | --- |
| Computer | 0.353 s | 0.278 s | 0.278 s | 21% |
| Pi 4 | 3.10 s | 2.66 s | 2.64 s | 15% |
| Pager | 41.4 s | 37.0 s | 36.9 s | 11% |

On the Pager the median wall time fell from 47.7 s to 42.8 s. Its other daemons share the one core,
and stretched two of the fifteen runs by over 12 s.

Peak memory rose by about 110 KiB on the Pager, to 12.6 MiB. The bench's binary grew by 39 KB
there, 48 KB on the Pi and 58 KB on the computer.

## Other levels

The 2.3 MB export, in MB of CSV a second, seven runs each.

| Host | Level | miniz_oxide | zlib-rs 0.6.8 | zlib-rs 0.6.9 |
| --- | --- | --- | --- | --- |
| Computer | 1 | 387 | 728 | 721 |
| | 6 | 58.5 | 158 | 159 |
| | 9 | 36.5 | 73.5 | 74.4 |
| Pi 4 | 1 | 73.4 | 85.7 | 103 |
| | 6 | 8.27 | 21.2 | 21.4 |
| | 9 | 5.10 | 10.7 | 11.2 |
| Pager | 1 | 6.84 | 5.18 | 5.25 |
| | 6 | 0.70 | 1.49 | 1.49 |
| | 9 | 0.45 | 0.86 | 0.87 |

| Level | miniz_oxide | zlib-rs, both versions |
| --- | --- | --- |
| 1 | 577,500 bytes | 617,563 bytes |
| 6 | 415,686 bytes | 422,674 bytes |
| 9 | 414,975 bytes | 420,252 bytes |

- **Level 9 is not worth its time.** It saves 0.6% of the file on zlib-rs, for about twice the CPU.
- **Level 1 trades size for time.** On zlib-rs it makes a file 46% larger than level 6.
- **On the Pager miniz_oxide is the faster of the two at level 1.**

## What 0.6.9 changes

- **Its CRC-32 fix shows on the Pager and does not matter there.** A CPU without CRC instructions
  uses a table, which 0.6.8 copies on each use. The checksum alone went from 52 to 60 MB/s. It is
  about 2.5% of the compression's time, so the whole gains under 1%.
- **The Pi gains 20% at level 1** and 4% at level 9.

## Simulated captures understate the gain

A `wartui bench` capture of 279,193 sightings saved 9% on the computer, 5% on the Pi and 1% on the
Pager. Its rows have no position and random addresses, and miniz_oxide compresses them faster than
real rows. On the Pager zlib-rs was 1.3× as fast on them, against 2.0× on the drive. Bench
compression on a real capture.

## rustix misreads the clock on the Pager

`rustix::time::clock_gettime` (rustix 1.1.6) returned process CPU times of about 10^18 seconds on
32-bit MIPS under musl. The values fit a 32-bit `timespec` read as a 64-bit one, which was not
traced further. The Pager's figures come from `/proc/self/stat` instead. wartui does not call it.

## What this does not settle

- **The phone apps.** They build on the same crate, and neither was measured.
- **A capture past one 20 MB part.** The largest CSV here was 6.7 MB.
- **An upload.** Nothing was sent to either site.
