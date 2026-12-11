# 32-bit MIPS builds with Zig 0.17.1 — bench on a 24KEc

Measured on 2026-12-02 on a WiFi Pineapple Pager, a MIPS 24KEc V5.5 (`/proc/cpuinfo`) running
musl Linux. Every build was linked on macOS with rustc 1.102.0-nightly (`75a3786af 2026-11-30`),
cargo-zigbuild 0.24.1 and Zig 0.17.1, using the command in
[the manual's § "Building for 32-bit MIPS"](../crates/wartui/README.md#building-for-32-bit-mips).

## The static-pie fault

The reproducer is
[`mips-smoke`](https://github.com/wowy/pagerctl-rs/blob/f6bae55fc1ca4f1f1b782145544d5c46828e11ea/crates/mips-smoke/src/main.rs)
from [pagerctl-rs](https://github.com/wowy/pagerctl-rs), the Pager's graphics and input library in
Rust. It is a minimal binary, not wartui. It prints a few lines, then starts one thread and joins
it. This is the order in which the fault showed on Zig 0.16. Each build changes one thing from the
documented command: the relocation model (`RUSTFLAGS="-C relocation-model=pic"` gives static-pie)
or the strip (`--config profile.release.strip=false`).

| Relocation model | Strip | Link | On the 24KEc |
| --- | --- | --- | --- |
| `pic` (static-pie) | yes | Fails: undefined `heap.SmpAllocator.alloc` and `heap.PageAllocator.map`, referenced by `zigc` | — |
| `pic` (static-pie) | no | Links, `static-pie linked` | Prints, then `Illegal instruction` at the thread start (exit 132) |
| `static` | yes | Links, `statically linked` | Runs, thread joins, exit 0 |
| `static` | no | Links, `statically linked` | Runs, thread joins, exit 0 |

Zig 0.17.1 has both faults found on 0.16, so `.cargo/config.toml` keeps
`-C relocation-model=static`.

The SIGILL is not an FPU instruction. The 24KEc has no FPU, but every build carries the soft-float
ABI (`.MIPS.abiflags` `fp_abi` 3) and no COP1 instruction in `.text`. The kernel emulates the one
trapping instruction the builds do use, `rdhwr $29` (the thread pointer): `std`'s print path reads
it, and every print before the thread succeeded.

## wartui at `695fb61f`

The documented command fails to compile `nusb` 0.2.9, which `wartui-usb` takes on Linux:

```
error[E0308]: mismatched types
   --> nusb-0.2.9/src/platform/linux_usbfs/device.rs:303:26
303 |                 tv_nsec: duration.subsec_nanos() as i64,
    |                          ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ expected `i32`, found `i64`
```

`nusb` builds a `rustix::time::Timespec`. On MIPS, rustix uses its libc backend unless
`--cfg rustix_use_experimental_asm` is set. The libc backend types `tv_nsec` as `c_long`, which is
32 bits on 32-bit MIPS. rustix's raw-syscall backend, used on 32-bit ARM, types it `i64`. So the
cast fails only where rustix falls back to libc. `nusb`'s `main` has the same line.

With `RUSTFLAGS="-C relocation-model=static --cfg rustix_use_experimental_asm"`, the same command
builds `wartui` as a 15.1 MB static, stripped executable. That build has not run on the device.

**Resolution.** `wartui-usb` leaves `nusb` out on 32-bit MIPS, and `--usb-fd` with it: the Pager
has serial ports of its own. The rustix cfg was not taken because it is global. It would also move
crossterm, the TUI's terminal I/O, and tempfile onto rustix's experimental raw-syscall backend.
The documented command now builds `wartui` unchanged. That build has not run on the device either.

**Follow-up, 2026-12-11.** The 32-bit MIPS build includes `nusb`, and `--usb-fd` with it. The root
`Cargo.toml` patches it to a fork of 0.2.9 whose one change casts `tv_nsec` to whatever type rustix
gives it. The Pager's Bluetooth adapter needs it there
([`pager-findings.md`](pager-findings.md) § "Bluetooth from the Pager — a central on usbfs,
2026-12-11"), and that section's scratch central ran on the 24KEc with the same fix. `--usb-fd`
has not run on the Pager.
