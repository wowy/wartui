# wartui on a WiFi Pineapple Pager — bench on D0:1C and 9E:A8

Measured on 2026-12-04 on a WiFi Pineapple Pager running firmware 2.1.0 Stable, on OpenWrt 24.10.1
(r28597) and Linux 6.6.86. The Pager is an MT7628AN, a MIPS 24KEc V5.5 at 580 MHz, with 251 MB
of RAM and no swap. The bridge's CH343 was on the Pager's USB-A port throughout. Two bridges ran,
both on firmware 3.0.0 with radio 0.1.0. 9E:A8 was a bare board, powered by the port. D0:1C was
on its carrier-10 with the carrier's supply, and nodes N1 to N10 ran 0.7.3.

`wartui` was built at `ed6af67f` with the command in
[the manual's § "Building for 32-bit MIPS"](../crates/wartui/README.md#building-for-32-bit-mips),
on nightly-2026-12-01, cargo-zigbuild and Zig 0.17.1. It is a 15 MB static, stripped executable.
The TUI ran from a second build of the same commit, with the rustix fix in § "The TUI" applied
through `cargo --config patch`.

A computer reached the Pager as `root@172.16.52.1` over its USB-C Ethernet. Every figure below is
from that SSH session, a capture, or a log, unless the text says it is the operator's word.

**A stray shell skewed some timings.** A loop of the bench's own ran at about 92% CPU from
22:33Z to 23:04Z. It overlaps the payload probe's loop rate, every `ports` and `status` run on
9E:A8 and the first `sniff`. It does not touch the payload's stop timing, which is the
firmware's own timer, or anything after 23:04Z.

## Results

| Check | Result |
| --- | --- |
| **Gate: the CH343 enumerates on the USB-A port** | Yes: `cdc_acm`, `/dev/ttyACM2`, on the internal hub |
| **Gate: the engine keeps up with a full fleet** | Yes, at a desk's load: 10 nodes, 12 min, 0 dropped, 0 batches lost |
| The port powers a bare P4 board | Yes. 9E:A8 ran 8 min on it with no reset |
| `wartui ports` with nothing attached | Lists nothing, in 0.06 s. The CH347F is not offered |
| `ports` and `status` with Hak5's `pineapd` running | `status` failed 23 of 27, `ports` hung 3 of 23 |
| `ports` and `status` with `pineapd` off the port | 10 of 10 each, in 0.10 s and 0.18 s |
| `wartui run`, as built | Fails: `preparing the terminal: Not a tty (os error 25)` |
| `wartui run --gps bridge`, with the rustix fix | Ran 12 min. Draws at 212×77, modals included, by the operator's word |
| `wartui --sim 14`, with the rustix fix | Ran 5 min. wartui used 35% of the CPU and 20 MB resident |
| The clock after 20 min off, with no network | Within 1 s of the computer's, and 64 ms off NTP 72 min later |
| How the firmware stops a payload | `SIGINT` to the process group, `SIGKILL` about 1.0 s later |
| The network, as a Wi-Fi client | DNS, ping and HTTPS work. Upload was not run |

## USB

- **The port is on an internal hub.** The Pager's EHCI has one port, to an FE1.1s hub
  (`1a40:0101`). The hub carries the MT7921U Wi-Fi and Bluetooth chip (`0e8d:7961`) at `1-1.2`,
  the CH347F (`1a86:55de`) at `1-1.3`, and the USB-A port at `1-1.1`. The CH343 enumerates there
  at full speed, asking 138 mA.
- **No udev, and the musl port scan works.** `/sys/class/tty` exists. serialport's musl fallback
  lists `ttyACM*` from it and skips the three platform UARTs, `ttyS0` to `ttyS2`. The CH347F is
  `ttyACM0` and `ttyACM1`, bound to `cdc_acm`, and wartui offers neither.
- **The firmware makes its own `/dev/serial` links, and its `by-id` name is the hub's.** There is
  one `by-id` link, `usb-1a40_USB_2.0_Hub-if`, which pointed at the CH347F's `ttyACM1` at boot
  and moved to the CH343's `ttyACM2` when the bridge was plugged in. The last device plugged owns
  the name. `by-path` is per port: `1.1_1-1.1:1.0` is the USB-A port. wartui named the bridge by
  the `by-id` link.
- **The port powers a bare P4 board.** 9E:A8 booted at the plug, at 22:44:30Z, and its `Ready`
  8 minutes later still gave that boot, with reset cause `PowerOn`. Its radio rail read 3.22 V.
  The kernel logged no over-current. D0:1C ran on its carrier's supply.

## Hak5's `pineapd` reads the bridge's port

The Pager's recon daemon is configured to read a GPS on the USB-A port, and it opens whatever is
there:

```
pineapd.@pineapd[0].pineapgps='1'
pineapd.@pineapd[0].gpsdevice='/dev/serial/by-path/1.1_1-1.1:1.0'
```

`gpsd` is configured for the same port and disabled. With the bridge plugged in, `pineapd` held
`/dev/ttyACM2` open beside wartui and logged `opened gps device …, detecting baud rate`, then
`no gps data detected … at any baud rate, will keep trying`. Two readers on one tty share its
bytes, and wartui's lock is advisory.

| Bridge | `status` | `ports` | `sniff`, 15 s |
| --- | --- | --- | --- |
| 9E:A8, `pineapd` on the port | 3 of 17 | 8 of 13 found it, 2 not answering, 3 hung | — |
| D0:1C, `pineapd` on the port | 1 of 10 | 8 of 10, 2 not answering | ~40 heartbeats, 19 undecodable |
| D0:1C, `pineapd` off the port | 10 of 10, 0.14–0.20 s | 10 of 10, 0.10–0.11 s | 149 heartbeats, 0 undecodable after `Ready` |

- **A failed `status` got its `Ready` and lost the reply.** The undecodable frames in `sniff`
  begin mid-content, inside a relayed NMEA sentence or a bridge log line: the stretch before
  them went to `pineapd`.
- **A hung `ports` blocked in `read`**, MIPS syscall 4003, on a blocking descriptor, for 174 s
  until `SIGTERM`. serialport calls `read` only after `ppoll` reports data, so `pineapd` read the
  bytes in between. `timeout` ended the two later hangs at 15 s.
- **Ports are now read non-blocking (#469).** A reply another reader takes reads as "not
  answering" rather than a hang.
- **Stopping `pineapd` does not hold.** procd respawns it at once (`respawn 0 1 0`).
- **Turning off its GPS does.** After `uci set pineapd.@pineapd[0].pineapgps=0`, left
  uncommitted, a restart starts it with no `--gpsdevice`. Nothing then holds the tty. The bench ran
  that way from 23:04Z. A reboot, or `uci revert pineapd`, restores it.

## Load

### A real fleet

`wartui run --gps bridge` on D0:1C with N1 to N10, from 23:14 to 23:26Z, 12 minutes. The capture
was copied to the computer, and `wartui analyze` read it there.

| Figure | Value |
| --- | --- |
| Frames | 2,002 received, 0 dropped, host read 2,002 |
| Batches lost between node and host | 0 |
| Heartbeats per node | 163 each, N1 to N10 |
| Store | 0 dropped, slowest commit 33 ms, queue peak 15 |
| Behind ≥100 ms | Once, 139 ms, in the first 0.5 s, caught up in 417 ms |
| Sightings | 526 of 111 networks, peak 64/s and 149/min |
| Capture growth | 332 kB to 532 kB with its WAL, about 17 kB/min |
| CPU, the whole Pager | 33–36% busy, against 8–11% idle before it |
| CPU, wartui | ~25%, inferred from the whole-Pager figures |

The sampler looked for `wartui` by name, and the build that ran was `wartui-rustixfix`, so it
recorded no per-process figures for this run. A desk is not a drive. The peak of 64 sightings/s
says little about a fleet in traffic.

### The simulator

`wartui --sim 14`, from 23:29 to 23:34Z, 5 minutes, sampled every 30 s by process.

| Figure | Value |
| --- | --- |
| CPU, wartui | 34.5–36.3% in every sample |
| CPU, the whole Pager | 42.9–44.7% |
| Resident memory | 19.8 MB at the start, 20.1 MB at the end, peak 20.2 MB |
| Threads | 7 |
| Frames | 972 read, 0 store dropped, slowest commit 23 ms, queue peak 43 |
| Sightings | 230 of 115 networks, peak 115/s |

The simulator runs its fleet inside the same process, and the view redraws at 212×77 all the
while. The CPU hardly differs between 972 frames in 5 minutes here and 2,002 in 12 minutes on the
real fleet, so most of it is the redraw and the simulator rather than the records. That is
inferred, not measured.

**The simulator's stamps run backward, and the lag reads a step back as 72 minutes behind.**
`analyze` reports `behind ≥100 ms 5 times (worst 4,294,969 ms)`. Past the start-up backlog,
260 ms, the log shows three spells. Each opened on a frame stamped 0.1 to 1.1 ms before the one
ahead of it, from another slot. `note_arrival` takes the bridge's elapsed time as
`rx_us.wrapping_sub(last_rx_us)`, so a step back wraps to about 4,295 s. The longest spell lasted
4.9 s, and the engine takes heartbeats read in it as history. The real fleet's 12 minutes stamped
nothing backward.

## The TUI

**The build as documented cannot start its view on the Pager.** `wartui run` fails at
`preparing the terminal` with `Not a tty (os error 25)` in an interactive SSH session whose
`stty size` reads 77×212.

- **Reading the terminal works.** A C program on the same musl, and rustix's `isatty`,
  `tcgetattr` and `tcgetwinsize`, all succeed on stdin, stdout and `/dev/tty`.
- **Setting it fails.** rustix 1.1.6's `tcsetattr` returns `ENOTTY`, and crossterm's
  `enable_raw_mode` and `ratatui::try_init` with it.
- **The cause is rustix's libc backend on MIPS.** It assumes `TCSANOW` equals `TCSETS`
  (`0x540e`), as glibc defines it there. musl defines `TCSANOW` as 0 on MIPS too, so the
  `TCSETS2` request wraps to an ioctl the kernel does not know, and the `TCSETS` fallback sends
  request 0. serialport sets the port through `nix` and libc's own `tcsetattr`, so the bridge
  link is unaffected.
- **A fix measures the action from `TCSANOW`.** rustix's `tests/termios`, run on the Pager, fail
  five `tcsetattr` tests on rustix's `main` and pass them with it. The fix is on
  `wowy/rustix`'s branch `fix-mips-musl-tcsetattr` and is not yet upstream.
- **With the fix, the view works over SSH.** The operator opened the GPS and settings modals at
  212×77 with no fault.
- **A run that fails here still creates its capture.** The failed start left a 77 kB `.db`.
- **An `ssh -tt` session from the computer has no controlling terminal**, so `/dev/tty` fails
  there with `ENXIO`. The operator's interactive session has one.

## The clock

**The clock holds without a network.** The Pager was off for about 20 minutes with its client
Wi-Fi off. At 105.9 s of uptime it read 22:28:28Z, within 1 s of the computer's.

- The Pager has a battery-backed real-time clock: `/dev/rtc0` is a PCF8563 on I2C (`0-0051`), and
  `hwclock -r` read the same time.
- **No network set it.** `ntpd` runs with the OpenWrt pool, but the Pager had no default route,
  only `172.16.52.0/24` on `br-lan`, and `logread` shows no `ntpd` line. Its first lines are
  stamped 22:26:59Z, 17 s after boot and before the USB-C link came up.
- The timezone is `<-06>6`.
- **The zone is in `/etc/TZ` alone.** On 2026-12-14 the file, a symlink to `/tmp/TZ`, held
  `<-06>6` and a newline. `TZ` was unset in an SSH session and in the firmware process that starts
  payloads. `/etc/localtime` was a symlink to `/tmp/localtime`, which did not exist, and there was
  no `/usr/share/zoneinfo`. So build v0.3.0-222-gfe78d532 read local time as UTC and
  named captures six hours ahead: one started at 13:21:33 on 2026-12-12 is
  `wartui-2026-12-12-19-21-33.db`.
- **It drifted 64 ms.** Once the Pager had a network, at 23:39Z, a query-only `ntpd -n -q -w` put
  it 0.063 to 0.066 s behind a stratum-3 server, about 72 minutes after that offline boot. It
  set nothing.

## Payloads

A probe payload logged its environment and every catchable signal, in the shell and in a child
in the same process group, and wrote a line every second, then every 0.05 s. The operator
started it from the Payloads menu and stopped it with the B button, which asks for confirmation.

| | |
| --- | --- |
| Interpreter | `/bin/bash`, whatever the shebang says |
| Script | A copy, `/tmp/payload-<n>.sh` |
| Working directory | The payload's own directory |
| Parent | `/pineapple/pineapple` |
| Process group | Its own: the payload's PID |
| Environment | `PAYLOAD_HOME` and `_PAYLOAD_HOME`, both the payload's directory with a trailing slash, `PWD` and `SHLVL` only. No `HOME`, no `PATH` |

**Stopping it sends `SIGINT` to the process group, then `SIGKILL`.** In both runs the shell
caught the `SIGINT`, and its foreground `sleep` ended at the same instant, so the signal went to
the group. The shell then wrote more lines and died with no trap line. Its child died with it. In
the second run, the last line came 0.96 s after the `SIGINT`, and the next was due 0.13 s later:
the `SIGKILL` came 0.96 to 1.09 s after it. The first run agrees, at 0.14 to 1.1 s.

`wartui run` takes `SIGTERM` and `SIGHUP` as a stop (`Terminate` in `main.rs`). Its view reads
ctrl-c as a key in raw mode and installs no `SIGINT` handler, so the firmware's stop ends a
capture at once, with no orderly exit. The commands without a view, `status`, `sniff`, `ota` and
the flashes among them, catch `SIGINT` and close the link.

`LED` is a bash script. It takes a color (`R`, `G`, `B`, `Y`, `C`, `M`, `W`) and a pattern
(`SOLID`, `SLOW`, `FAST`, `VERYFAST`, `SINGLE` to `QUIN`, `ISINGLE` to `IQUIN`, `SUCCESS`), or a
state: `SETUP`, `FAIL` and `FAIL1` to `FAIL3`, `ATTACK` and `STAGE1` to `STAGE5`, `SPECIAL` and
`SPECIAL1` to `SPECIAL5`, `CLEANUP`, `FINISH` and `OFF`. `/usr/bin` holds the other payload
commands beside it, `VIBRATE`, `WIFI_CONNECT`, `BATTERY_PERCENT` and `UI_TAKEOVER` among them.

## Network

The operator turned on Client Mode under Network in the Pager's UI and joined a network. That
brought up `wlan0cli`, a managed interface on 2.4 GHz channel 11, beside the two monitor
interfaces, and a default route over it. DNS resolved, `ping` reached 1.1.1.1 with no
loss in 21 ms on average, and `uclient-fetch` fetched an HTTPS page in 1.15 s. The payload
command `WIFI_CONNECT` exists too and was not tried.

**`wartui upload` was not run.** The operator judged general connectivity enough. Two things an
upload needs hold: wartui bundles its CA roots (`webpki-roots`), and the clock, which TLS checks
certificates against, is right.

## Battery and health

- **The battery is a power-supply device, not hwmon.** `/sys/class/power_supply/bq27546-0` is a
  TI bq27546 gauge: `VOLTAGE_NOW` 4171000 µV, `CURRENT_NOW`, `CAPACITY` 100, `TEMP`,
  `CHARGE_FULL_DESIGN` 2000000 µAh. The only hwmon device is `mt7921_phy1`. wartui's health
  reader looks for hwmon `battery`, so it records no battery on the Pager. Since #468 the reader
  falls back to the power-supply battery, so Pager captures record it. The reader records the
  gauge's `capacity` as `battery_pct`.
- **There is no thermal zone**; the SoC is an MT7628AN. Two sensors exist: the Wi-Fi chip's
  hwmon `mt7921_phy1` `temp1_input`, and the battery gauge's `temp`. The About menu's temperature
  is the battery gauge's: on 2026-12-06 the gauge read 566 (56.6 °C) while About showed 56, and
  the Wi-Fi chip read 57–59 °C. The health reader falls back to the gauge's `temp` on a host with
  no thermal zone, so Pager captures record it as `soc_temp_mc`.

## Bluetooth

- **The adapter is the MT7921U's**, `hci0` on `btusb`, named `MTK MT7961 #1`, USB at `1-1.2`.
- **A D-Bus system bus runs** (`/var/run/dbus/system_bus_socket`), and `bluetoothctl`, `btmgmt`
  and `hciconfig` are installed. **`bluetoothd` does not run.**
- **Hak5's `blue5` runs on the adapter for recon.** `blue5ctl status` reads `adapter up`,
  `lescan yes`, `classic yes`, `active no`, and it had seen 110 devices. Whether it leaves the
  adapter to another program was not tried here; § "Bluetooth to the bridge through BlueZ"
  below tries it.

## Storage and memory

- **The root overlay is on the eMMC**, with 3.3 GB free of 3.6 GB. `/root/loot` is on it.
  `/tmp` is a 123 MB tmpfs.
- **About 110 MB is available** at rest, of 251 MB.

## What this settles

- **USB in V1 works on the Pager once `pineapd` is off the bridge's port.** The bridge goes in
  the USB-A port with no hub of its own, and the port powers a bare board. With `pineapd` on the
  port, `status` failed 23 times in 27.
- **The engine keeps up with ten nodes at a desk**, using ~25% of the CPU, inferred from the
  whole-Pager figures.
- **No clock-from-GPS step is needed.** The RTC holds the time without a network.
- **A payload gets about a second to stop**, and only after a `SIGINT` to its whole group. A
  `wartui run` stopped that way today skips its orderly exit.

## What this does not settle

- **A drive's load.** The desk peaked at 64 sightings/s, and wartui's own CPU and memory were not
  sampled in that run.
- **A flat battery.** A Pager switched off probably still powers its RTC from its battery, so
  20 minutes off says nothing about a battery run down to empty. The issue's hour off was not
  run.
- **Whether the firmware's B-button stop reaches a payload that reads the buttons itself.** The
  probe read none.
- **Fourteen nodes on the Pager.** D0:1C's carrier has ten.
- **An upload from the Pager.** Neither site was contacted.
- **Whether a real bridge ever stamps a frame before the one ahead of it.** Only the simulator
  did here, and a step back reads as an hour behind.

## `wartui-pager` over USB — bench on 9D:6C, 2026-12-05

The same Pager ran `wartui-pager`, the Pager app of #464, from a payload. The bridge was 9D:6C,
on firmware 3.0.0 with its carrier-14, and nodes N1 to N14 ran 0.7.3. The app was built at
`a6652e4c`, then at `b1af9e8f` for the last stop, with the command in
[the manual's § "Building for 32-bit MIPS"](../crates/wartui/README.md#building-for-32-bit-mips).
The payload was a bench wrapper of #466's design: the binary in the background, its stop
forwarded, and the screen taken with `UI_TAKEOVER`.

| Check | Result |
| --- | --- |
| Connecting, then the capture at the bridge's `Ready` | Yes. 14 nodes joined within 1 s. No file existed before the `Ready` |
| The wait for a GPS fix | The fix held 3 s in, so the scan started on its own |
| Start without a fix | With the antenna off, A started the scan 6.7 s into the wait |
| Settings from the buttons | The fan went 30%, 40%, 80%, 30% in the bridge's reports, and `wartui.toml` was saved |
| Power-cycle from the buttons | N1 answered `Done`, and heartbeated again 2 s later after a power-on reset |
| Stop from the buttons | 1,383 rows written, 0 dropped, no port held |
| `pineapd` given back | `pineapgps` read `1` after every stop, and `pineapd` ran |
| The firmware's B stop | Never offered while the app held the screen, for a short or a 10 s press |
| A stop by signal | Exited 0.19 s after the signal, with the capture closed out |

**The first try found no bridge.** The kernel saw no device on the USB-A port, `1-1.1`, at all.
Kapton tape covered the cable's plug. Once it was off, the bridge enumerated and the waiting app
connected.

**The firmware's B stop does not reach an app that reads the buttons.** Neither a press nor a
hold of over 10 s brought up the firmware's prompt. The app's Stop capture, then Exit, is the
only orderly way out of the payload. A stop by signal was measured instead, from SSH, the way
the firmware stops a payload: `SIGINT` to the payload's process group, then `SIGKILL` 1 s later.
Busybox's `kill` takes no `--` before a negative process group.

**At `a6652e4c` the stop did not fit in the second.** The capture committed about 0.14 s after
the `SIGINT`, and `pineapd` was given back at 0.16 s. The binary exited only at 0.98 s, so the
`SIGKILL` killed the payload's shell before its exit trap's `UI_RELEASE`. The screen stayed on
"stopping the capture...". Once released by hand, the firmware reported that the payload
"experienced an error during execution and has exited". The firmware's commands are slow: each
is a bash script that sources `/lib/hak5/commands.sh`. Over SSH, `LED FINISH` took 0.37 s and
`UI_RELEASE` 0.35 s, and the app sent `LED FINISH` on its way out.

**At `b1af9e8f` it fit.** On a signal the app sends no `LED FINISH`. The payload's exit trap runs
`UI_RELEASE; LED FINISH` under `setsid`, in a session of its own, which the `SIGKILL` to the
payload's group does not reach. `pineapd`'s restart survived the `SIGKILL` the same way, in its
own process group.

| Step, after `stop signal received` | At |
| --- | --- |
| `capture stopped written=310 dropped=0` | 0.161 s |
| `link closed`, `transports closed` | 0.163 s |
| `pineapd`'s GPS given back | 0.184 s |
| `device stopped`, `runtime shut down`, exit 0 | 0.189 s |

From the payload's side, the binary exited 0.21 s after the `SIGINT` and the release began at
0.27 s. The payload ended with no error. The capture held its end time and passed SQLite's
integrity check.

**At `51707656` the give-back went first, and the commit slowed.** That build gave `pineapd` back
before it stopped the session, so that a slow commit could not leave `pineapd`'s GPS off.

| Step, after `stop signal received` | At |
| --- | --- |
| `pineapd`'s GPS given back | 0.072 s |
| `capture stopped written=559 dropped=0` | 0.450 s |
| `link closed`, `transports closed` | 0.453 s |
| `device stopped`, `runtime shut down`, exit 0 | 0.462 s |

The commit took 0.38 s against 0.16 s before. `pineapd`'s restart, started ahead of it, likely
competed with it for the one core; that is inferred, not measured. The binary exited 0.57 s
after the `SIGINT`, and the release began at 0.62 s, with no error and the capture closed out.


**At `e3566606` the commit goes first again, and `pineapd` right after it.**

| Step, after `stop signal received` | At |
| --- | --- |
| `capture stopped written=365 dropped=0` | 0.218 s |
| `pineapd`'s GPS given back | 0.238 s |
| `link closed`, `transports closed` | 0.239 s |
| `device stopped`, `runtime shut down`, exit 0 | 0.247 s |

The binary exited 0.28 s after the `SIGINT`, and the release began at 0.34 s, with no error and
the capture closed out.
**A payload's second `wait` needs a guard.** A trap interrupts the first `wait` on the binary,
and the second waits for its exit. A binary that exits on its own is reaped by the first, and
the second then returns 127, so the script checks `kill -0` before it waits again.

### What this does not settle

- **A stop from the firmware itself.** Its B stop never fired, so the stop was sent from SSH.

## Bluetooth to the bridge through BlueZ — spike on 9D:6C, 2026-12-06

The spike for #467, on the same Pager on firmware 2.1.0, against 9D:6C on firmware 3.0.0 with its
carrier-14. `wartui` was built at `e9cb55aa`, then with `LIST_WITHIN`, the transport's wait for
the OS's device listing, raised from 5 s to 30 s. `pineapd`'s GPS was turned off, uncommitted,
while the bridge was on the USB-A port.

| Check | Result |
| --- | --- |
| `blue5` stopped with its init script | Restarted about 1 s later by Hak5's `pineapple` daemon |
| `system.@pager[0].bluetooth_enabled=0`, uncommitted | The daemon still restarted `blue5` |
| `blue5.main.hci=1`, uncommitted, and `blue5` restarted | Held. `blue5` waits for an `hci1` that is absent, and the daemon leaves it |
| `bluetoothd` started on `hci0` after that | BlueZ 5.72, powered at once. `Pairable: no` until turned on |
| A scan for the bridge through btleplug | Found 9D:6C in about 3 s |
| BlueZ's listing of its devices | 6.9 s for 49 devices in btleplug's `peripherals()`, past `LIST_WITHIN`'s 5 s |
| `wartui bluetooth pair`, window opened over USB | Failed 4 of 4: `AuthenticationCanceled` |
| The same, after a reboot | Failed the same way |

**The adapter does not send the host's data.** `btmon` shows the connection complete, then BlueZ's
SMP Pairing Request (bonding, Secure Connections, NoInputNoOutput) 100 ms later and an ATT
Exchange MTU 150 ms after that. No `Number of Completed Packets` event follows, and no ACL packet
arrives. The bridge disconnects the Pager 3 s after the connection, as it drops a silent
central: its status counted 0 pairings, 0 failed pairings and 4 unbonded kicks. `hciconfig`
counted the ACL packets handed to the driver (`TX acl:2` on the fresh boot, with no errors) and
none received in any LE run (`RX acl:0`). The link layer stayed up for the 3 s, so the radio
connected. The MT7921U took the host's ACL packets over USB and never sent them. § "Bluetooth
from the Pager — the ACL endpoint" below finds why: btusb writes them to the wrong endpoint.

**Neither test cleared it.** It failed the same with the MT7921U's own Wi-Fi, `wlan1mon`, down.
It failed the same after a reboot, before anything had power-cycled the adapter. That rules out
a re-probe later in the day. It does not rule out a wrong probe order at boot, which Hak5's
`/etc/init.d/btusb` says leaves btusb without its URBs: a reboot repeats the boot's probe.
`blue5` only scans, so nothing on the Pager is known to have used the adapter's ACL path.

**btleplug's listing is slow on this CPU.** `peripherals()` alone took 6.9 s for 49 devices, and
wartui's own reads added 0.3 s. One run of `bluez-async` 0.9.0 also panicked in a worker,
`No match with that id found`, when a match was removed; the command went on.

**A fresh setup of the adapter did not help either.** `blue5 -R` resets the controller through a
raw socket after the kernel has set it up, so the kernel's setup was gone in every run above.
Taking `hci0` down and up after moving `blue5` ran MediaTek's setup again, and the pairing failed
the same way. The controller reported 32 LE buffers of 251 bytes and 6 ACL buffers of 1,021.

**Classic fails the same way, so the fault is not in LE.** An `l2ping` from the Pager to the
computer's adapter connected over BR/EDR. One ACL packet arrived from the computer, the first the
Pager received all day. Neither of the Pager's two was completed, and no echo came back.

The Pager has no usbmon, so whether the bulk-out transfers to the adapter complete was not seen.
The adapter's interface 0 has two bulk-out endpoints, `0x01` and `0x02`.

The Pager was left as it was found: both uncommitted changes reverted, `blue5` on `hci0`,
`pineapd`'s GPS on and `bluetoothd` stopped.

## Bluetooth from the Pager — the ACL endpoint, 2026-12-10

A second look at #467 on the same Pager, firmware 2.1.0, with 9D:6C on firmware 3.0.0 on its
carrier-14's supply and no USB cable. The question was what could get a Bluetooth link working on
the Pager's own hardware. The USB-A port is wanted for a GPS receiver, so an external Bluetooth
dongle was ruled out.

**btusb sends ACL data to the MT7921U's command endpoint.** Sent to the other bulk-out endpoint,
the Pager's ACL reaches the bridge, and the bridge answers.

| Check | Result |
| --- | --- |
| One ACL packet through btusb, during an `l2ping` | The URB completed: `TX bytes` rose by 63, 49 in all for 7 commands and 14 for the ACL packet. The controller answered it as an unknown command, opcode `0x0032` |
| HCI loopback, ACL on `0x01`, btusb unbound | 3 of 3 writes timed out. Nothing echoed, no `Number of Completed Packets` |
| HCI loopback, ACL on `0x02` | 3 of 3 echoed on `0x82`, each with a `Number of Completed Packets` |
| LE connection to 9D:6C, ATT Exchange MTU Request on `0x02` | Completed in 50 ms. The bridge answered MTU 182 99 ms after the request |
| The same on `0x01` | The write timed out, and the bridge dropped the silent central at 3 s |
| blue5's own vendor commands | None. The capture's only vendor commands are btmtk's WMT setup and shutdown |

### Someone hit this before

A Pager payload author reported the same fault to linux-bluetooth on 2026-03-02, on the same chip,
SoC, OpenWrt and kernel, with the same BT patch, build 20240219111427: "MT7921U: ACL data
misrouted as HCI commands — firmware never processes bulk-OUT ACL"
([ratatoskr](https://ratatoskr.run/linux-bluetooth/2026/03/9704593),
[archive](https://github.com/linux-mailinglist-archives/linux-bluetooth.vger.kernel.org.0/commit/4ae0a3528775ee920ab44e839e3af33514f2b646)).
In loopback his ACL bytes came back inside a Loopback Command event, read as opcode `0x2032`. A
CSR8510 on the same host worked, and a newer patch (20251223) broke `HCI_Reset`. The thread had no
replies. Payloads that use Bluetooth on the Pager carry an external CSR8510 or RTL8761B for this
reason ([brainphreak/pineapple_pager_bluetooth_alsa_driver](https://github.com/brainphreak/pineapple_pager_bluetooth_alsa_driver)).

### The endpoints

The Pager's `/sys/kernel/debug/usb/devices` lists the Bluetooth interface's endpoints in this
order:

| Interface | Endpoints | Driver |
| --- | --- | --- |
| 0, `e0/01/01` | `0x81` interrupt in, **`0x01` bulk out**, `0x82` bulk in, **`0x02` bulk out**, `0x8f` interrupt in | btusb |
| 1 | `0x83`/`0x03` isochronous, alternates 0–6 | btusb |
| 2 | `0x8a`/`0x0a` interrupt (ISO) | none |
| 3, vendor | Wi-Fi: `0x84`, `0x85` in, `0x04`–`0x09` out, `0x86` | mt7921u |

An ALFA AWUS036AXML has the same layout
([morrownr/USB-WiFi#222](https://github.com/morrownr/USB-WiFi/issues/222)). btusb takes the first
bulk-out endpoint for ACL, which is `0x01`, and sends commands over the control endpoint.
MediaTek's own `btmtkusb.c` takes `0x01` as its command pipe, `bulk_cmd_tx_ep`, and sends ACL to
the next bulk-out, `0x02`
([btmtkusb.c](https://github.com/NothingOSS/android_kernel_modules_nothing_mt6886/blob/HEAD/connectivity/bt/linux_v2/usb/btmtkusb.c)).
Current mainline still picks the first bulk-out for MediaTek. Why x86 users of
the same dongles have not reported it is not known. Bluetooth on them looks rarely used.

### How it was run

- **The byte count, with btusb bound.** blue5 was moved to an absent `hci1`, as in the spike
  (`blue5.main.hci=1`, uncommitted), and `l2ping` ran against the bench Mac. btusb adds to
  `stat.byte_tx` only when a URB completes without error. The 63 bytes are 7 commands, 49 bytes
  in all, and the run's one ACL packet, 14 bytes. That packet was the kernel's L2CAP Information
  Request on the new link, handle 50 with flags 0, so its header began `32 00`. **The controller
  answered it with a Command Status for opcode `0x0032`, "Unknown HCI Command"**: it read the ACL
  header as a command. That is the March report's misroute, whose `0x2032` was the same handle
  with flags 2. `l2ping`'s `connect` waited until the Mac reset the link after 4 s, so its echo
  was never sent. The spike counted two ACL packets on 2026-12-06, and which two was not
  recorded.
- **The probe, with btusb unbound.** A scratch program, not committed, drove interface 0 through
  usbfs (`/dev/bus/usb/001/004`) with raw `USBDEVFS_CONTROL` and `USBDEVFS_BULK` ioctls. `nusb`
  does not build for this target (`crates/wartui/README.md` § "Building for 32-bit MIPS"). It sent
  commands as btusb does, class requests on the control endpoint. It read events on `0x81` and ACL
  on `0x82`, and wrote ACL to the endpoint named. btusb was unbound from `1-1.2:1.0` and `1.1`
  through sysfs, and bound again after. `HCI_Reset` answered at once: an unbind sends no WMT
  `FUNC_CTRL` off, so the controller stayed set up.
- **Loopback.** `Write Loopback Mode` gave an ACL handle. Three 8-byte packets on `0x02` came back
  0.4–107 ms later on `0x82`, each with a `Number of Completed Packets`.
- **The bridge.** `LE Create Connection` to the bridge's static random address completed in
  710 ms. An ATT Exchange MTU Request of 185, sent at once on `0x02`, completed 50 ms later. The
  C6 answered with 182, its `ble::ATT_MTU`, 99 ms after the request. A disconnect closed it.
- **The two `0x01` results differ.** btusb's one ACL URB to `0x01` completed and was answered as
  a command, but the probe's writes there timed out after 1 s each, with no answer. The probe ran
  after btusb's write. Perhaps the command pipe stalls on a packet it cannot parse. That is
  inferred, not tested. Either way nothing reaches the air.
- **blue5.** A `btmon` capture across a restart of blue5 on `hci0` shows blue5's raw socket
  taking the adapter down and up. The only vendor commands are btmtk's WMT: a patch query that
  answers "already loaded", then `FUNC_CTRL` on, and `FUNC_CTRL` off on the way down. blue5
  leaves no vendor state of its own.

The Pager was left as found: the uci change reverted, btusb bound to both interfaces, blue5 on
`hci0`, no `bluetoothd`, and the probe removed from `/tmp`.

### What else the inventory found

- **Hak5 loads btusb late on purpose.** `/etc/hotplug.d/usb/05-btusb-after-mt7921` loads it once
  mt7921u has bound, since mt7921u's probe resets the shared device. `/etc/init.d/btusb` is the
  fallback. btusb is a module (`vermagic 6.6.86 mod_unload MIPS32_R2 32BIT`), beside `btmtk` and
  `btintel`. Bluetooth's core is built in.
- **Hak5 publishes its kernel changes**, as a diff against OpenWrt's `target/linux` plus the DTS
  ([hak5/wifipineapplepager-kernel](https://github.com/hak5/wifipineapplepager-kernel)). The diff
  touches no Bluetooth driver. The DTS exports GPIO 6 as `mt7921-power`.
- **blue5 only scans.** `blue5ctl`'s verbs are `status`, `scan`, `new`, `end` and `wigle`
  ([pager-mcp](https://github.com/nemanjan00/pager-mcp)). Its init script stops `bluetoothd`
  whenever it starts. Hak5's `remote_id_monitor` payload reads `btmon` and stays off the
  controller.
- **The Pager has a management AP, off.** `wireless.wlan0mgmt` is an AP on the 2.4 GHz `radio0`,
  disabled, beside the client `wlan0cli` and `wlan0mon`. The open, WPA and enterprise APs are
  off too.
- **No python3**, and opkg needs a network. debugfs is mounted, with `usb` and `bluetooth` in it.

### The ideas, ranked

Idea 1 goes on in § "Bluetooth from the Pager — a central on usbfs, 2026-12-11" below.

| # | Idea | Cost and upkeep | Risk | Where it stands |
| --- | --- | --- | --- | --- |
| 1 | **wartui owns the adapter through usbfs.** A central on TrouBLE (whose 0.8 has central SMP) over a `bt-hci` transport on usbfs, with ACL on `0x02`, behind `pipe::Radio` | Large: the transport, the GATT client and bonds, on `wartui-desktop` for the Pager. It skips BlueZ and btusb's data path. It still needs btusb to set the controller up first (patch, WMT `FUNC_CTRL` on), unless it does that over usbfs too, which is untried | btusb unbound for the capture and bound again after. blue5 is off Bluetooth meanwhile, as #467 planned | Proven down to ATT |
| 2 | **A patched `btusb.ko`**: for MediaTek with two bulk-outs, ACL on the second. Built from OpenWrt 24.10.1 with Hak5's diff, and swapped in by the payload | A small patch, but an OpenWrt kernel build per Hak5 firmware. #467's BlueZ design then works unchanged, with its slow listing | A kernel module that doesn't match fails to load, or worse. A reboot restores the stock one | Not run. It needs a module build and approval to `insmod` |
| 3 | **Fix it upstream and at Hak5.** A btusb patch in reply to the March thread, and a report to Hak5 with this section's evidence | An email and a post | None | Not sent: the user's call |
| 4 | **Provision the bond over USB.** The bridge and host share an LTK once over USB, and the Pager encrypts with `LE Enable Encryption`, a command | Firmware and a host command. It would spare idea 1 its SMP | It changes how the bonded-only rule is met, not the rule | Design only |
| 5 | **Wi-Fi instead.** The C6 joins the Pager's management AP and opens TCP | Large: Wi-Fi and TCP on the C6, beside BLE, plus credentials and a `tcp` transport | Coexistence costs the phones' link, and the bridge shows up in its own scan | Not needed now |
| 6 | Connectionless BLE: commands in the Pager's advertising, the stream over a connection | Large on both sides | It gives up the bonded-only rule | Not needed now |
| 7 | An external USB dongle or an ESP32 relay stick | ~$10 | Takes the USB-A port the GPS needs | Ruled out by the operator |
| 8 | usbmon, a different BT patch, or a vendor-state reset | — | — | Not needed: the probe settled it |
| 9 | ESP-NOW injected on a monitor interface | Fragile: pineapd hops channels, and monitor mode doesn't ACK | — | Listed only |

### What this settles

- **The MT7921U carries the Pager's Bluetooth data once it is sent to `0x02`,** in loopback and
  in an ATT exchange with the bridge. The fault in the spike is btusb's choice of endpoint, and
  `0x01` answers ACL as a command.
- **Nothing found so far stands between the Pager's ACL and the air.** blue5 leaves no vendor
  state, and the patch Hak5 ships carries ACL both ways. Pairing and the stream are untested,
  below.

### What this does not settle

§ "Bluetooth from the Pager — a central on usbfs, 2026-12-11" below settles the pairing and the
cold start.

- **A pairing, a bond and the subscribed stream through usbfs.** The probe stopped at ATT.
- **Throughput and power** of a link on `0x02`.
- **A cold start through usbfs.** The probe found the controller already set up by btusb. From a
  controller switched off, it would need WMT `FUNC_CTRL` on, untried.
- **Whether the patched module loads**, and whether `0x02` behaves the same under btusb.
- **Why other MT7921AU users have not reported it.**

## Bluetooth from the Pager — a central on usbfs, 2026-12-11

Idea 1 of the section above, benched before it was built: can a program on the Pager own the
MT7921U through usbfs, start it from cold, and hold wartui's link with 9D:6C? It ran on the same
Pager, firmware 2.1.0, with 9D:6C on firmware 3.0.1. Two scratch programs, not committed, did the
work: the probe from 2026-12-10, with MediaTek's WMT commands added, and a central on TrouBLE over
`nusb`, with the cast that 32-bit MIPS needs fixed
([`mips-build-findings.md`](mips-build-findings.md)).

**Both work.** The Pager pairs with the bridge, keeps the bond, and reads the host stream over its
own Bluetooth.

| Check | Result |
| --- | --- |
| `HCI_Reset` after WMT `FUNC_CTRL` off | Unanswered for 3 s: the controller is cold |
| `FUNC_CTRL` on, then `HCI_Reset` | Answered within 10 ms |
| A 5 s legacy scan after that | 9D:6C heard 30 to 37 times |
| Pairing, window opened over USB | LE Secure Connections, Just Works. Bonded, and encrypted 1.2 s after the connection |
| The GATT link | MTU 182, Up and Down found, `Identify` answered by a `Ready` for 3.0.1 |
| A new process with the saved bond | Encrypted 400 ms after the connection, with no second pairing |
| The stream, 60 s | 1,224 frames, 87.8 KB, longest gap 240 ms |
| Back to btusb after `FUNC_CTRL` off and a drain | btmtk's setup is clean, in about 200 ms |

### The cold start

- **blue5 leaves the controller on.** Moved to the absent `hci1`, it only closes its raw socket,
  and `hci0` stays up. An unbind sends no `FUNC_CTRL` off either, so a program that takes the
  adapter then finds the controller on.
- **WMT answers come by polling.** The host reads a vendor control-in (`0xC0`, request 1, value
  48, 64 bytes) until it returns bytes. One read can hold two answers, and a query can be answered
  twice, so an answer can belong to an earlier command. They are matched by operation.
- **`FUNC_CTRL` on is enough.** The first cold starts sent btmtk's patch-state query before it. A
  later one sent `FUNC_CTRL` on alone and worked: 878 reports in 5 s, 34 of them 9D:6C's. btusb
  also writes an endpoint-reset register first, with request type `0x5E`, which `nusb` cannot
  send. Cold starts without it worked too. So `power_on` sends neither the query nor the register
  write.
- **The firmware was already loaded**, by the patch query's answer. Loading it stays btusb's job.

### The link

- **It ran on the 2M PHY at an 80 ms interval**, TrouBLE's default parameters. The bridge's status
  gave its owner as Bluetooth, and the central as encrypted and bonded.
- **The 60 s of frames** were 836 from nodes, 361 logs, 13 fleets, 12 statuses and 1 error.
- **The central's identity is the controller's public address.** No random address was set.
- **TrouBLE misreports a resumed bond.** It gave `PairingComplete` with no bond, on a link the
  bridge counted as bonded with no new pairing. Success is not to be read from that event.

### The faults met

- **A stale WMT answer fails btusb's setup.** One left queued when btusb was bound gave "Wrong op
  received 6 expected 1" and "Failed to set up firmware (-5)", with `hci0` down and blue5 without
  an adapter. Unbinding, draining and binding again recovered it. `power_off` drains for this.
- **A killed central leaves its connection behind.** After a `kill -9` the controller kept the link
  and sent its data to the next process. TrouBLE aborted on the unknown handle `0x200`, because its
  receive loop runs before its own `HCI_Reset` completes. Dropping all input until that reset's
  Command Complete fixed it, with 2 packets dropped. The reconnect then took about 8.7 s, while the
  bridge held the dead link to its supervision timeout.
- **`nusb`'s detaching claim binds the driver again when it drops.** A normal exit bound btusb again
  about 3 times in 5, and a `kill -9` never did. It left btusb on `1-1.2:1.1` alone once.
- **Unbinding `1-1.2:1.1` alone hung the kernel**, and the watchdog rebooted the Pager. Only ever
  write `1-1.2:1.0` to btusb's `unbind` and `bind`. Unbinding it releases `1.1` too.
- **`uci set` back to the old value leaves a pending change.** `uci revert blue5` clears it.

The Pager came back from that reboot as found: no uci change pending, btusb bound, and blue5 on
`hci0`.

### `hci_check`

`crates/wartui-usb/examples/hci_check.rs` drives `UsbHci`, the transport built from this, with no
host stack on it. It was cross-built for the Pager and run with btusb unbound from `1-1.2:1.0` and
blue5 moved, as above. Three runs passed every step:

| Step | Run 1 | Run 2, controller already off | Run 3, after a `kill -9` |
| --- | --- | --- | --- |
| A reset goes unanswered for 2 s | Yes | Yes | Yes |
| `power_on`, with its drains and reset | About 0.35 s | About 0.35 s | About 0.35 s |
| ACL of 12, 512 and 1025 bytes in loopback | Echoed and completed | Echoed and completed | Echoed and completed |
| 9D:6C's advertisements in 5 s | 39 | 35 | 32 |
| `power_off` | Clean | Clean | Clean |

- **A whole USB packet ends an HCI packet.** The 512-byte ACL packet has no short transfer after
  it, and it was read at once. So a read asks for one USB packet at a time.
- **`FUNC_CTRL` off is answered by a controller already off**, in run 2.
- **With btusb bound, the open is refused** as in use, and the adapter is left alone.
- **btusb stayed unbound after every exit**, the killed one included: a plain claim binds nothing.
  The kill came during the scan, with no connection up.
- **btusb took the adapter back clean**, and blue5 scanned on `hci0` again.

Two more runs, the second after another `kill -9` mid-scan, passed every step once the transport
also dropped what an earlier owner left unread: waiting WMT answers before each `FUNC_CTRL`, and
100 ms of input before the reset. `power_on` then took about 0.37 s, and 9D:6C was heard 39 and 40
times. No run killed a process with a connection up, which `link` below does, or caused a failed
transfer.

### `link`

`crates/wartui-central/examples/link.rs` runs wartui's own driver over `CentralRadio`, the TrouBLE
central built from this, on `UsbHci`. It was run the same way later that day, and 9D:6C was reset
over USB to open its pairing window. The bench started no scan.

| Run | Result |
| --- | --- |
| `pair`, no bond held | Paired 0.8 s after the device was heard, and the bond saved with mode 0600 |
| `stream`, 60 s, in a new process | Connected in 0.9 s on the bond. 1,232 frames, none undecodable, no drop, longest gap 189 ms |
| `stream`, 20 s, after a `kill -9` with the link up | Connected in 4.6 s. 411 frames, none undecodable, no drop |
| The same again | Connected in 4.5 s. 412 frames, none undecodable, no drop |

- **The bond held through all of it.** The device counted one pairing from the first status to the
  last, and the central as encrypted and bonded.
- **The link ran at a 22.5 ms interval**, MTU 182 and the 2M PHY. The scratch central's was 80 ms.
  Both streams ran at about 1.5 KB/s, so the device set that rate and not the link (inferred).
- **A killed process costs the next one about 4 s.** The device holds the dead link to its
  supervision timeout, now 4 s, and gives that as the reason it ended.
- **TrouBLE refused no packet**, by its own count, on any run that ended by itself.

The central then changed, to see an encryption through before it closes a link it was told to give
up. The same runs passed again: 1,231 frames in 60 s, and a connection 4.5 s after a `kill -9`. A
scratch program gave up connections 20 to 614 ms after asking for each, and then connected once
more:

| Central | Connections given up | After them |
| --- | --- | --- |
| Before the change | 10 | Every call failed with "the device disconnected" until the program ended |
| After it | 32, among 58 that were made | Connected. Each took 177 ms at most to let go |

### `link pair`, through the shared flow

`link pair` then became the flow `wartui bluetooth pair` runs (`wartui_app::ops`), over the central
in place of BlueZ. It was run that evening against 9D:6C, reset once over USB between the first run
and the second. Each run was a process of its own.

| Run | Result |
| --- | --- |
| Window closed, no bond held here | Not kept: the device ended the link. No bond file was written |
| Window open | Paired and proved 1.4 s after the device was heard |
| Again | Held already, proved in 0.8 s. The bond file did not change |
| Again, with `--fresh` | The bond removed, and a new one made and proved in 1.5 s |
| `stream`, 10 s, on the new bond | 212 frames, none undecodable, no drop. The device counted two pairings |

- **The device hangs up before the pairing is done.** It ended the link with 0x13 about 0.2 s after
  the pairing began. The flow first read that as a lost link and said it could not pair. A link the
  device ends during a pairing is now its refusal.
- **9D:6C held a bond for this Pager from the runs above**, and the C6 refuses such a host at its
  Pairing Request outside the window (inferred from its source). A device that holds none was not
  run. By its source it lets the pairing finish and then disconnects.

### What this settles

- **The Pager holds wartui's Bluetooth link on its own adapter**: a pairing, a bond that outlives
  the process, and the subscribed stream.
- **A cold controller starts over usbfs** with `FUNC_CTRL` on, once btusb has loaded its firmware.
- **The adapter goes back to btusb clean** after `FUNC_CTRL` off and a drain.

### What this does not settle

- **A controller with no firmware.** `power_on` reports one that answers no reset as not set up.
  That path has not run.
- **A long link.** The longest stream was 60 s.
- **A device that lost its bond**, and a link lost while it encrypts. Both ran only against virtual
  controllers.
- **Throughput and power** of the link, and what it costs the Pager's CPU. No run started a scan
  or filled the link.
- **Whether the patched module loads**, and **why other MT7921AU users have not reported the
  fault**, both as on 2026-12-10.

## `wartui-pager` over Bluetooth — bench on 9D:6C, 2026-12-11 and 12

The Pager app of #467, with its Link row, its Pair device item and the helper that holds the
Pager's Bluetooth, with its config and bonds in `/tmp`. Most runs were over SSH, the buttons pressed
by a script that wrote input events to `/dev/input/event0`, which broke the Pager's own buttons
(below). The last was from a payload, with the buttons pressed by hand. The first evening 9D:6C ran
firmware 3.0.1 and its 14 nodes 0.7.3, and the next morning 3.0.4 and 0.8.0.

| Check | Result |
| --- | --- |
| The Link row | Saved at every one of 45 presses |
| Pair device, window closed | Refused with the reason. Nothing kept |
| Pair device, window open | Paired in about 3 s. Again: already paired |
| Pair device, two devices near | Refused to choose: `several devices are near: power off the others` |
| A capture with no pairing held | Refused, naming Pair device |
| A WiFi capture, nodes on 0.8.0 | 14 nodes, MTU 182, 61 networks in 119 sightings over 2 minutes. 1,273 rows written, 0 dropped |
| From a payload, by hand: Link, Pair device, a WiFi capture, Stop, Exit | Paired. 80 networks in 150 sightings over 2 minutes, 2,703 rows written, 0 dropped. The Pager's own screen and buttons worked after it |

**Every exit gave the Pager's Bluetooth back**: btusb on both interfaces, no pending `uci` change to
blue5, and blue5 scanning.

| Exit | Bluetooth back after |
| --- | --- |
| Stop capture | 1.5 s from the link's close |
| B while it was getting Bluetooth ready | About 1.5 s |
| `SIGINT` to the group, then `SIGKILL` 1 s later | About 0.5 s from the `SIGKILL`. All 1,390 rows were saved within 0.25 s of the `SIGINT` |
| `SIGKILL` of the app's group | About 2 s |
| `SIGABRT`, for a crash | About 1.5 s |
| `SIGKILL` of the app and the helper | The next launch repaired it in about 1.5 s |

### A radio thread that never slept

The first build took 94.5% of the Pager's one core and left it 0% idle. The waker tokio's
`block_on` polls with can differ from its own clone by vtable address in an optimized build.
embassy compares wakers with `will_wake`, read each poll's waker as a new one, and woke the thread
again: about 10,000 polls a second. Polled with a clone of that waker, which equals its own clones,
the app takes 4 to 5% and leaves the Pager 80 to 86% idle, scan running or not. The earlier benches
of the central did not measure the processor.

**tokio 1.55.0 needs no such clone.** Its `block_on` waker has one static vtable
(tokio-rs/tokio#8819). Measured on 2026-12-24 with D0:1C on 3.1.3 and 10 nodes, from the
`v0.4.0-113-gc3a47f7d` payload, which polls with tokio's own waker, in windows of 10 s:

| Of the one core | The app | Its Bluetooth threads | The Pager idle |
| --- | --- | --- | --- |
| Linked, before the first sighting, 2 windows | 3.0 and 4.2% | 0.4 and 0.6% | 83 and 75% |
| Scanning, 13 windows | 2.1 to 3.9% | 0.1 to 0.4% | 68 to 82% |
| No wartui running | | | 84 and 86% |

The capture also took sightings from the Pager's own Wi-Fi, in 6 GHz only.

### Do not press the Pager's buttons from a script

Each open of `/dev/input/event0` for writing made the firmware open the device once more and keep it
open. The script opened it twice a press. After 17 presses the firmware held it 35 times, and the
Pager's real buttons did nothing until a reboot. It likely read each press 35 times (inferred).
The payload run by hand left it holding one. Ask for the buttons to be pressed instead.

Twice, a scripted run that started and canceled a USB capture also left the firmware's `UI_RELEASE`
hanging, with the screen on the app's last picture, until a reboot. The same steps by hand, from the
installed v0.3.0-rc.1 payload, gave the screen back. A USB capture restarts `pineapd` as it starts
and as it ends, and did so in both. The script is the likely cause, but the same steps over SSH
without it were not run.

### What this does not settle

- **A long capture**, the longest being 3 minutes, and one with Bluetooth scanning on the nodes.
- **A `uci commit` by someone else during a capture**, which would save blue5's moved setting. The
  app corrects it afterwards. Only tests have run that path.

## Keeping the screen on — the backlight, 2026-12-11

Can a program keep the Pager's screen on, dimmed or at full brightness, and still leave POWER and
the Pager's own settings alone (#623)? A shell script over SSH ran for about 4.5 minutes on the same
Pager, firmware 2.1.0. It woke the screen about every 4 s and read the backlight's level as it went.

**It can.** Waking the screen through the daemon's own socket holds it on, and a level written
under that holds too.

| Check | Result |
| --- | --- |
| `POST http://localhost/api/pager/display/wake` on `/tmp/api.sock` | 200 every time |
| The first, with the screen off at level 1 | Level 16 |
| A wake about every 4 s, for 75 s | Level 16 throughout, with no dim |
| 5 written to the backlight, with the same wakes, for 75 s | Level 5 throughout. The daemon never rewrote it |
| 16 written back | Held |
| POWER | Level 1, and it stayed there while nothing woke it |
| An ordinary button after that | Level 16 |
| After the last wake | Level 5 at 15 s, level 1 at 60 s |
| `uci changes` at the end | Empty |

### The app on the Pager, 2026-12-12

`wartui-pager --sim 14` at `c7573d5a`, started over SSH with the buttons pressed by hand, and the
level read once a second.

| Check | Result |
| --- | --- |
| `normal`, a capture running | Level 5 at 15 s, level 1 at 60 s |
| `awake, dimmed` for 172 s | Level 5 throughout, ordinary buttons included |
| `awake, full` for 130 s | Level 16 throughout |
| POWER, then a button, in both | Level 1, then 16 in full and 5 in dimmed |
| Stop capture, then Exit, from dimmed | 16 written back as it exited, then dimmed and off |
| `SIGINT` on Home, from dimmed | 16 written back within the second. Level 5 at 13 s, level 1 at 58 s |
| `SIGKILL` on Home, from dimmed | Level 5 until the Pager turned the screen off 58 s later |
| `uci changes` after each | Empty |

### The backlight and its config

- **The level is `/sys/class/backlight/backlight_pwm/brightness`**, 0 to 16. Off is 1, not 0.
- **The config is `system.@pager[0]`**: `lcd_brightness` 16, `dim_brightness` 5, `dim_timeout` 15 and
  `lcd_timeout` 60. `/rom/etc/config/system` holds the same values.

### Read from the daemon's code

These come from a disassembled copy of `/pineapple/pineapple`, Hak5's daemon. The bench above agrees
with them where it looked, and did not look at all of them.

- **It writes the level only as the screen changes** between on, dimmed and off. The bench saw
  this: a 5 written under it stayed for 75 s.
- **`UI_TAKEOVER` leaves its timers running**, so the screen goes dark under a payload that has
  taken it.
- **A wake restarts both timers as a button does**, and writes the level only when the screen is
  dimmed or off. It saves nothing.
- **The shortest dim timeout it takes is 5 s**, so a wake every 4 s always lands first.
- **The lowest dim level it takes is 2.**
- **It lowers its own brightness when the Pager is hot**, and a wake uses that lowered value.
- **`POST /pager/preferences/set` saves to the Pager's config**, so wartui does not use it.

### What this settles

- **A wake every 4 s keeps the screen on**, at the Pager's own brightness or at a level written over
  it.
- **POWER can be told from a dim by the level**, so a program that looks first can leave a dark
  screen alone.
- **Nothing needs undoing when the wakes stop**, beyond a level written over the daemon's.

### What this does not settle

- **A stop signal during a capture that holds the screen at 5.** The app writes the level back before
  the commit, and only a signal on Home was run.
- **An ordinary button just after a `kill -9` at that level**, before the Pager next dims. By the code
  the screen stays at 5 until it does.
- **Dimming against heat.** The Pager never got hot enough.
- **What a lit screen costs the battery.** The Pager was on USB-C power.

## `wartui-pager` with a USB GPS receiver — bench on 9D:6C, 2026-12-12

Does a GPS receiver on the USB-A port place a Bluetooth capture's rows, and does `pineapd` get it
back (#637)? The operator ran two Bluetooth captures by hand on the same Pager, firmware 2.1.0, from
a payload of its own built at `88723aff`. The receiver is a CP2104 at 115200 baud, plugged straight
in. 9D:6C has no receiver. A shell loop over SSH noted about once a second which process had the
port open. The screens are the operator's word.

**It does, and `pineapd` read the receiver again after a button stop and after a `SIGKILL`.**

| Step | Result |
| --- | --- |
| The take | `pineapd`'s GPS off 1.8 and 1.9 s after the adapter was taken, which it adds to a start |
| The search, at 9600, 38400, 4800 then 115200 | Settled about 5 s after the capture started |
| The fix | 19 s later, and 1 s later in the second capture. The scan then started by itself |
| Wait box and header | Named `/dev/ttyUSB0` |
| Receiver pulled | The port was let go of at once, and the header said it was no longer attached |
| Plugged back in, 29 s later | Read again from 9 s after it appeared, and a fix 15 s after that |
| Rows of the first capture | 310 placed by `gps`, 11 with no position |
| Rows of the second, when it was killed | 85 of 85 placed by `gps` |

| `pineapd` given back | Button stop | `SIGKILL` of the app alone |
| --- | --- | --- |
| Adapter and `pineapgps` back, from the link's close or the kill | 3.9 s | About 4.5 s |
| `pineapd` opened the receiver | About 5 s after that | About 5 s after that |
| Journal | Empty | Empty |

- **wartui used 4.4% of the processor** over 20 s of scanning, and its GPS thread 0.2%.
- **The Pager's internal ports were never open in wartui** in any sample.
- **The give-back leaves a pending change**, `pineapgps='1'`, the value in flash. `uci changes`
  lists it until a reboot, as after a USB capture.
- **`pineapd` had a 3D fix again** 26 s after the `SIGKILL`, by its own log.

### What this does not settle

- **A device whose own receiver has a fix, or talks without one**, beside a USB receiver. Only tests
  have run the handover between the two.
- **A hub on USB-A**, with the receiver alone or sharing it with the device.
- **The firmware's own stop**, `SIGINT` then `SIGKILL` to the group. Here the app alone was killed.
- **A receiver plugged in after a capture started without one**, and one that comes back under
  another name.
- **A USB capture started while the helper is still giving back**, which is refused.

## 6 GHz Wi-Fi from the Pager's radio — spike, 2026-12-17

The spike for #749: can a capture take the Pager's 6 GHz sightings, which the nodes cannot hear?
It ran on the same Pager, on firmware 24.10.1 build 20261116, over SSH, with reads only: `iw`,
`uci show`, `ps`, `/proc`, `sqlite3 -readonly`, `pineapd`'s query client and `GET` requests to the
`pineapple` daemon's socket. Nothing was written, started or stopped. No device was attached.

**It can, and without changing anything on the Pager.** `pineapd` already hops every 6 GHz channel
on the MT7921U, and the daemon serves what it hears as JSON.

| Check | Result |
| --- | --- |
| Regulatory domain | `country US: DFS-FCC`. 5925–7125 MHz is `NO-OUTDOOR, PASSIVE-SCAN` at 12 dBm |
| 6 GHz channels | The MT7921U (`phy1`) lists all 59 20 MHz channels, 1 to 233, each `no IR`: it listens and never transmits there. The MT7628 (`phy0`) has no 6 GHz |
| Does `pineapd` hop 6 GHz? | Yes, by default. `pineapd.wlan1mon.bands` is `2,5,6`, and it hops 95 channels on `wlan1mon`: 11 at 2.4, 25 at 5 and 59 at 6 GHz, 200 ms each |
| The hop, sampled 45 s from `iw dev wlan1mon info` | Each channel revisited every 19.6 to 19.9 s, and 64% of the time on 6 GHz |
| Recon while `pineapd` runs `--recon=false` | Live. The flag only stops the log to `/root/recon/recon.db`. Recon held 104 access points, 19 of them on 6 GHz |
| What it heard on 6 GHz | 5 channels at the desk. Every network named was WPA3-SAE. The rest were hidden, with no SSID |

### Three ways to read it

| Route | What it is | Cost at one read a second |
| --- | --- | --- |
| `GET /api/recon/wifi/devices?type=ap&pagesize=N&page=K` on `/tmp/api.sock` | The `pineapple` daemon's API, which Hak5's payload commands call and the app already wakes the screen through | The daemon from 1.7% to 5.3% of the core at `pagesize=32`. `pineapd` unchanged, 1.6–1.8%. 0.02–0.07 s a request |
| `_pineap RECON APS format=json bytime=true` | `pineapd`'s query client, a C++ program, over its own socket | 16–21% more of the core, nearly all of it starting the program: 0.23 s wall a run. `pineapd` +0.5% |
| `/root/recon/recon.db` | SQLite, written only while recon logging is on | Not written: logging is off by default |

The client's socket speaks an undocumented protocol, so the API is the route: one request from the
app costs no program start, and `std`'s Unix socket reaches it with no `libc` and no `unsafe`.

- **The API answers newest first**, in pages of `pagesize` (50 by default), with the server's time
  beside them. `type=ap` leaves the clients out. It takes no filter by band or time.
- **An HTTP/1.0 request gets a `Content-Length` and a plain body.** HTTP/1.1 gets a chunked one.
- `pineapple` was 67 MB resident and `pineapd` 9.4 MB, with 109 MB available.

### What a result carries

Each access point has its BSSID, when it was last heard, in Unix seconds, its signal, frequency and
channel, and one entry per SSID it beaconed: the SSID, its bytes as hex, channel, frequency, signal,
a frame count, when that SSID was last heard, and an `encryption` bitmask. The API's
`encryption_str` is only the protocol (`WPA2`), so the bitmask is the detail. Hidden networks have
an empty SSID.

The bitmask, read against the client's detailed strings for the same networks:

| Bits | Meaning | How it is known |
| --- | --- | --- |
| 1, 2, 3, 4 | WEP, WPA, WPA2, WPA3 | The client's help |
| 4 + suite | The group cipher: 6 TKIP, 8 CCMP-128 | Observed |
| 18 + suite | Pairwise ciphers: 20 TKIP, 22 CCMP-128 | Observed |
| 33, 34, 37, 41 | The AKMs 802.1X, PSK, 802.1X-SHA256 and SAE | Observed |

Eight values were seen, from `0` (open) to WPA2/WPA3 transition (bits 3, 4, 34 and 41). Every 6 GHz
network that named itself was `[WPA3-SAE-CCMP128]`. The hidden 6 GHz entries with value `0` sat
beside SAE BSSIDs of the same access point, so they are BSSIDs whose security `pineapd` did not
read, not open networks: 6 GHz allows none. Bits for OWE and Suite B were not seen.

### How fresh it is

Read every second for 30 s, each entry whose last-heard time had moved was 0 to 2 s old at the
read: 285 in all, 28 of them on 6 GHz. The stamp is whole seconds. A 6 GHz network is heard only
in its channel's 200 ms, once every 20 s, and its stamp then moves.

### What this settles

- **A capture can take the Pager's 6 GHz sightings by reading `pineapd`'s recon** through the
  daemon's API, once a second. Scanning beside `pineapd` is not needed, and reading `wlan1mon`
  directly would need `libc` or `unsafe`.
- **The source changes nothing on the Pager**, so nothing needs giving back, on any exit.
- **6 GHz only.** The nodes dwell on 2.4 and 5 GHz, and `wlan1mon` gives each of those channels
  200 ms in 20 s. Its sightings there would be networks the fleet hears, stored again under another
  source, for almost nothing new.
- **The feed's 5 s limit holds**, on ages of 0 to 2 s at the read.

### The bench, 2026-12-17

Built from this branch, run from `/tmp` beside the installed payload with `[pager] wifi-6ghz =
true`, over Bluetooth to D0:1C (P4 3.1.2, ten nodes on 0.8.1), the USB GPS on USB-A. Two Wi-Fi
captures at the desk: one of 34 min ended with Stop capture and Exit, one of 3 min ended by
`SIGKILL` to the app's process group. The device restarted once 50 s into the first, when its
cable was moved; the scan started again by itself and the source never stopped polling.

| The first capture, 34 min | |
| --- | --- |
| Source state | `Running` 5 s after the capture started, at the scan's GPS fix, and never left it |
| Polls | 1,863, one page of 64 each. None failed and none paged on |
| Pushed | 1,471 sightings. The feed refused none as stale and dropped none as full |
| Age at the push, the oldest of each poll that pushed | 0.4 to 2.9 s, median 1.5 s, 90% under 2.2 s (366 polls) |
| Stored under the Pager's source | 484 rows, 14 a minute, after deduplication: 19 BSSIDs on channels 37, 69, 101, 149 and 197 |
| Placed | 484 of 484, by `gps` |
| Security | 454 `[WPA3_PSK]`, 30 `[UNDEFINED]`: the hidden BSSIDs beside SAE ones |
| The fleet's rows at 6 GHz | None: 2,070 rows from 2,412 to 5,805 MHz |
| Entries remembered | 18 at most |
| `wartui analyze` | 19 networks at 6 GHz of 239; `Pager Wi-Fi  wifi 484` under sources |

The second capture stored 51 rows under the source in 3 min, all placed, the oldest pushed 2.0 s
old.

| Processor and memory, 10 min of the first, sampled each 30 s | |
| --- | --- |
| The Pager, busy | 23% (20 to 27%) |
| `wartui-pager`, the whole app | 5.3% |
| `pineapple`, the daemon it reads | 7.3% (7.0 to 8.0%), against 1.7% at rest in the spike |
| `pineapd` | 1.9% |
| `wartui-pager` resident | 17 to 18 MB |
| Memory available | 61 to 66 MB, with the 15 MB binary in `/tmp`'s RAM |

| After each exit | Stop capture, then Exit | `SIGKILL` |
| --- | --- | --- |
| Adapter and `pineapgps` back | 3.2 s after the stop | 4 s after the kill |
| `pineapd`'s command line | As before | As before |
| `/api/pineap/interfaces/get` | As before: `2,5,6` on each, hopping | As before |
| `blue5` and btusb | Running, both interfaces bound | Running, both interfaces bound |
| `uci changes` | `pineapgps` `0` then `1`, the value in flash | The same pair again |

- **The engine's age stays under the limit.** It is the age at the push plus at most one drain,
  0.25 s, so at most 3.2 s here, against 5 s. The engine's own count of refusals is not stored.
- **The daemon pays 5 to 6% of the core**, more than the spike's 3 to 4%, which asked for 32 access
  points a page where the source asks for 64.
- **The source changed nothing on the Pager.** Every difference after an exit is the Bluetooth
  capture's own `pineapgps` pair, recorded above for captures without the source.

## The Pager's Wi-Fi in all channels and 6 GHz only — bench, 2026-12-17

The bench for #795: `[pager] wifi` set to `all-channels` or `6ghz-only`, where 6 GHz only has the
adapter helper set `pineapd.wlan1mon.bands` to `6`, uncommitted, in the same `pineapd` restart as
the GPS. Same Pager and firmware as the spike above, built from this branch and run from `/tmp`
beside the installed payload, over Bluetooth to D0:1C (P4 3.1.2, ten nodes on 0.8.1) with the USB GPS
on USB-A, at the same desk. Each run was checked against a snapshot taken before the first:
`pineapd`'s command line, `/api/pineap/interfaces/get`, `uci show pineapd`, `uci changes`, `uci show
blue5`, btusb's bound interfaces and `/tmp`.

| Run | Mode | Length | Ended by |
| --- | --- | --- | --- |
| 1 | 6 GHz only | 47.6 min | Stop capture, then Exit |
| 2 | All channels | 15.1 min | Stop capture, then Exit |
| 3 | 6 GHz only | 3.4 min | `SIGKILL` to the app's process group |
| 4 | 6 GHz only | 4.7 min | `SIGKILL` to the helper alone, then to the app's group, then a launch |
| 5 | 6 GHz only, over USB | 3.1 min | `SIGKILL` to the app's process group |

### 6 GHz only

| The first run, 47.6 min | 6 GHz only | The spike's bench, `2,5,6` |
| --- | --- | --- |
| `pineapd` | `--band wlan1mon:6`, `wlan0mon` still `2,5,6` | `--band wlan1mon:2,5,6` |
| The hop, sampled 44 s from `iw dev wlan1mon info` | 59 channels, all 6 GHz, each revisited every 12.1 to 12.3 s | 95 channels, each every 19.6 to 19.9 s |
| Source state | `Running` 4 s after the capture started, at the scan's GPS fix, and never left it. No poll failed | The same |
| Rows under the Pager's source | 877, 18.5 a minute | 484 in 34 min, 14.2 a minute |
| BSSIDs | 19, on channels 37, 69, 101, 149 and 197 | The same 19 |
| Rows a BSSID a minute | 0.97 | 0.75 |
| Gaps between one BSSID's rows | Mean 62 s; 6 of 858 over 90 s | |
| Placed | 877 of 877, by `gps` | 484 of 484 |
| Security | 786 `[WPA3_PSK]`, 91 `[UNDEFINED]` | 454 and 30 |

- **6 GHz only reaches the deduplication's ceiling.** The engine records a BSSID once a minute
  unless it is markedly stronger, so 19 BSSIDs give at most about 19 rows a minute. A 12 s round
  hears each one several times in that minute; a 20 s round missed some.
- **The restart costs no polls.** The helper restarts `pineapd` before the link opens, and the source
  polls only once the scan has its fix.

| Processor and memory, 5 min from `/proc`'s ticks | 6 GHz only | All channels |
| --- | --- | --- |
| The Pager, busy | 19.2% | 22.7% |
| `wartui-pager`, the app | 5.0% | 5.4% |
| `pineapple`, the daemon it reads | 4.9% | 7.2% |
| `pineapd` | 1.6% | 1.9% |
| The app, resident | 19 MB | 18 MB |
| The helper, resident | 6 MB | 6 MB |

### All channels

| The second run, 15.1 min | |
| --- | --- |
| `pineapd` | Unchanged but for the GPS: `2,5,6` on each interface |
| Rows under the Pager's source | 1,281, 85 a minute, all placed by `gps` |
| By band | 290 at 2.4 GHz (31 BSSIDs), 725 at 5 GHz (71), 266 at 6 GHz (19) |
| BSSIDs | 121. The fleet stored 178: 70 were in both, 51 the Pager's alone |
| Security, on the 70 in both | 63 the same token. The other 7 were hidden 2.4 and 5 GHz BSSIDs with no bits, which the source read `[UNDEFINED]` and the nodes `[OPEN]` |

**No bits off 6 GHz is open, hidden or not.** The 7 were all of the hidden 2.4 and 5 GHz entries
with no bits that the nodes also heard, and the nodes read each from its beacon. The source reads
them `[OPEN]` since this bench; on 6 GHz, which admits no open network, no bits stays
`[UNDEFINED]`.

### Every exit

| | Stop, then Exit | `SIGKILL` of the app | The helper killed, then the app | `SIGKILL` over USB |
| --- | --- | --- | --- | --- |
| Given back | 3.4 s after the stop | About 3 s after the kill | 3.3 s after the next launch's helper started | About 2.5 s after the kill |
| The helper's journal | Emptied | Emptied | Kept the record while both were dead: the adapter, `blue5`'s `hci`, `gps 1`, `bands wlan1mon 2,5,6` | Emptied. It held no adapter |
| `pineapd`'s command line, the interfaces API, `uci show pineapd` | As before | As before | As before, once the launch gave back | As before |
| `blue5` and btusb | As before | As before | As before, once the launch gave back | Never touched |

- **Every run left only `pineapgps` `0` then `1` in `uci changes`**, the value in flash, as captures
  without the source do. One `uci revert pineapd.<section>.pineapgps` at the end emptied the list.
  `bands` never appeared there: its revert leaves no line.
- **A killed USB capture gives `pineapd`'s GPS back**, which the helper now does for USB captures.
- **A `SIGKILL` from SSH leaves the screen taken.** An app started outside the payload takes the
  screen itself, and only its exit gives it back. Run 3 left the Pager's own screen frozen, with
  `Framebuffer is locked from writes` in its log, until `UI_RELEASE` ran over SSH. Under the payload
  the exit trap releases it.
- **The USB run had no receiver**, since the Pager's one USB-A port held the device, so its 46
  rows, all 6 GHz, have no position. The search said `NoReceiver`, as it should.

### What this does not settle

- **The feed's drops.** The source logs no count of sightings refused as stale or dropped as full.
  At 85 rows a minute in all channels, the store took every row the engine passed.
- **A drive.** At the desk all channels adds 51 BSSIDs to the fleet's 178. Moving, the fleet's hop and
  the Pager's differ more.
- **Someone else's `uci commit` during a capture**, which tests cover and the bench did not.

## The map's redraws at each `map refresh` — bench, 2026-12-23

Does a Map hold the rate `[pager] map-refresh` sets while it follows, and what does each rate cost
(#827)? The Pager ran `wartui-pager` over SSH at `5ce65d0b`, with a throwaway patch that opened the
Map by itself and moved the position north-east at about 30 m/s through San Francisco. The live map
ran on `--sim 14`, Map on Home with the CP2104 receiver on the USB-A port. Streets were on and
already saved, and territories off, with no key set. Each figure is one 30 s window, begun 8 s after
the first full frame, at step 12 with about 2,700 to 2,800 items a frame.

**It holds each rate, and a lower one costs wartui less of the CPU.**

| Map | `map refresh` | Frames a second | Between frames, least to most | CPU, wartui |
| --- | --- | --- | --- | --- |
| Live | `4 a second` | 3.99 | 208–298 ms | 18.2% |
| Live | `2 a second` | 2.00 | 462–544 ms | 11.2% |
| Live | `1 a second` | 1.00 | 934–1,069 ms | 7.4% |
| Home | `4 a second` | 3.96 | 153–366 ms | 14.4% |
| Home | `2 a second` | 2.00 | 481–542 ms | 7.3% |
| Home | `1 a second` | 1.01 | 920–1,051 ms | 3.9% |

- **`4 a second` stays the default.** A frame showed in 19 ms on average on the live map at that
  rate, 40 ms at worst, and in 26 ms on Home's, 103 ms at worst.
- **One live run at `4 a second` was dropped and run again.** A button was pressed during the live
  runs, and that one drew 3.01 frames a second with a gap of 1.5 s. The live run at `1 a second`
  was repeated too, and gave the same rate and 7.5% against 7.4%.
- **`pineapd` had its GPS setting back** after the runs of Map on Home.

### What this does not settle

- **The battery.** Nothing measured it.
- **A real drive**: a receiver's own fixes, streets fetched on the way, and a device's fleet.
- **A denser view**, such as step 14 or one near the 8,000 lines and spans a map draws.

## Bluetooth sightings from the Pager's adapter — spike, 2026-12-24

The spike for #752: can the Pager's Bluetooth adapter scan for a capture, so the fleet's Bluetooth
node goes back to Wi-Fi? It ran over SSH on the same Pager, on firmware 2.1.0 Stable, at a desk,
with D0:1C (P4 3.1.3, radio 0.1.0, ten nodes).

**It can, over either link.**

- **In a USB capture, Hak5's `blue5` scans, and the daemon serves what it hears.** Reading it
  changes nothing on the Pager.
- **In a Bluetooth capture, the adapter scans while it holds the link.** Eight runs had no lost and
  no garbled frame, and the link carried as much as without the scan.

### A USB capture: reading `blue5`

`blue5` keeps its results in memory. The `pineapple` daemon serves them on `/tmp/api.sock`, the
socket the Wi-Fi source reads:

| Request | What it gives |
| --- | --- |
| `GET /api/recon/bluetooth/devices?sort=last&pagesize=N&page=K` | The devices, newest first, with the server's time. `pagesize` is 1 to 500 |
| `GET /api/recon/bluetooth/status` | Whether `blue5` runs, its adapter, and whether it scans LE and classic |

Without `sort=last` the order is strongest first, which mixes in devices last heard minutes ago.
`blue5`'s own database is written only while its logging is on, and it is off by default.

| A device carries | |
| --- | --- |
| `mac`, `type` | The address, and `LE-P` (public), `LE-R` (random), `DUAL` or `BR` (classic alone) |
| `rssi` | The latest packet's signal. It moved only when `packets` did. Every device had one |
| `last_seen`, `packets` | When it was last heard, in whole Unix seconds, and how many of its packets were |
| `name`, `company` | When known. `blue5` scans passively by default, so few have a name |

| Read once a second, 60 polls at `pagesize=100` | |
| --- | --- |
| Answered | 60 of 60, 0.09 s each at the median and 0.14 s at most |
| Age of a device that had moved, at the read | 0 to 2 s: 1,863 at 0, 1,004 at 1 and 9 at 2 |
| Devices that moved between two polls | 51 at the median, 64 at most, so one page held them |
| Heard in the minute | 82 over LE, 7 of them named, and one classic alone |

| Processor, about 22 s each | Not read | `pagesize=50` | `pagesize=100` |
| --- | --- | --- | --- |
| `pineapple` | 1.8% | About 6% | About 9% |
| `blue5` | 1.8% | About 2% | About 3% |

**`blue5` hears most of what the fleet's node hears, and hears it weaker.** A USB capture ran in
WiFi + BT, with N10 on Bluetooth, while the API was read beside it for 315 s:

| Addresses heard | The fleet's node | Of those, `blue5` |
| --- | --- | --- |
| All | 108 | 89 |
| At -80 dBm or stronger, by the node | 85 | 84 |
| At -70 dBm or stronger, by the node | 55 | 55 |

`blue5` heard no LE address the node did not. Its strongest signal for an address was 14 dB under
the node's at the median. `blue5` heard 82 of its 89 in the first minute. The capture's own reading
of the Pager's Wi-Fi ran beside it, and `blue5` and btusb were untouched.

### A Bluetooth capture: scanning while linked

TrouBLE and `wartui-central` both take a scan while a link is up. A throwaway patch, not committed,
had `examples/link.rs` do so and count every advertising report. `wartui-pager --hold-adapter` took
the adapter for each batch and gave it back, so nothing else changed `blue5` or btusb.

Each run held the link for 60 s with the device scanning Wi-Fi. It then stopped that scan and kept 4
status requests outstanding for 10 s, which measures the link apart from what the fleet hears. The
scan was passive and legacy, with a 60 ms interval, and listened for all, half or a quarter of it.
The runs were interleaved, and each figure is both runs of its kind:

| | No scan | 25% | 50% | 100% |
| --- | --- | --- | --- | --- |
| Frames in 60 s | 614, 621 | 618, 612 | 608, 611 | 604, 598 |
| Status replies in 10 s | 213, 215 | 204, 206 | 212, 208 | 205, 217 |
| Round trip under load, median | 180, 179 ms | 198, 180 ms | 180, 180 ms | 183, 179 ms |
| Undecodable frames, drops, lost requests | 0 | 0 | 0 | 0 |
| Processor, the bench program | 0.8%, 0.8% | 4.5%, 4.2% | 7.8%, 7.6% | 11.6%, 11.1% |
| Advertising reports a second | | 56, 52 | 110, 104 | 165, 158 |
| Addresses in 60 s | | 75, 77 | 77, 76 | 76, 72 |
| Addresses in the 10 s of load | | 62, 67 | 72, 65 | 70, 71 |

- **The scan costs the link at most a few percent.** Listening all the time took 2.7% of the frames
  and 1.4% of the replies, and a quarter took 0.4% and 4.2%. The order is not the listening's, so
  most of it is the spread between runs.
- **It hears what `blue5` does.** Read for a minute between the two batches, `blue5` heard 72 LE
  addresses.
- **Listening less costs little at a desk.** A quarter of the time found as many addresses in a
  minute, and slightly fewer in 10 s.
- **The controller starts a scan in 2 to 16 ms** on a held link, and every report had a signal.
- **A connect ends the scan.** `CentralRadio` stops it first, since the controller refuses a connect
  while it scans. A second link on the same radio connected in 0.8 s, and the scan started again on
  it. The driver's own search for a device takes the one stream a scan yields to, so a source needs
  one of its own.
- **`refused packets` at a close is not the scan's.** One run logged that TrouBLE refused 2 packets
  as its link closed with requests outstanding. So did 1 of 9 short runs with no scan. No frame was
  garbled in either.

### The Pager afterward

`blue5`'s and `pineapd`'s settings read as before the first run, btusb held both interfaces and
`blue5` was scanning. `uci changes` lists `pineapgps` `0` then `1` once more for each time the helper
took it, as captures leave it, and `1` is the value in flash. The bench's files were removed from
`/tmp`.

### What this settles

- **A capture can take Bluetooth from the Pager over either link**, by two routes: the daemon's API
  over USB, and wartui's own scan over Bluetooth, where `blue5` is off the adapter.
- **The feed's 5 s limit holds** over USB, on ages of 0 to 2 s. Over Bluetooth a report arrives as
  it is heard.
- **A USB capture's source gives nothing back**, since it only reads. A Bluetooth capture's is
  covered by the adapter's own give-back.
- **#894 holds the source's plan.**

### What this does not settle

- **A drive.** Passing an advertiser gives it less time to be heard, so the 14 dB and a shorter
  listening may cost more than at a desk.
- **Whether the node freed for Wi-Fi is worth the addresses `blue5` misses.** No run compared the
  Wi-Fi.
- **A long capture**, and the battery.
- **A `DUAL` device's signal**, which may be from a classic packet.
- **A link that drops by itself while the adapter scans.** Each here was closed.

## The Pager's Bluetooth as a source — bench, 2026-12-25

The desk bench for #894: the source itself, in the payload built from `cf4dd14c`, run from the
Payloads menu on the same Pager with D0:1C (P4 3.1.3, ten nodes on 0.8.7). `Pager Bluetooth` and the
6 GHz `Pager Wi-Fi` were on, and each capture was WiFi + BT with no GPS fix.

**It works over either link, and no node was put on Bluetooth.**

| | USB | Bluetooth |
| --- | --- | --- |
| Length | 7.5 minutes | 7.8 minutes, one link drop among them |
| Read from | `blue5` | wartui's own scan |
| `Pager Bluetooth` sightings stored | 653 | 643 |
| Addresses | 118 | 90 |
| Signal | -103 to -42 dBm | -103 to -51 dBm |
| Sightings with a name | 61 | 74 |
| Rows and batches lost, garbled or undecodable frames | 0 | 0 |

- **Sightings came for the whole of each.** Over USB each full minute had 78 to 96. The two captures
  ran one after the other, so their address counts do not compare the routes.
- **A dropped link recovered with nothing pressed.** The device was power-cycled during the
  Bluetooth capture. The source went to `Waiting` with the link, a first connect timed out after
  10 s with the device off, and the second had the link and the scan back 22 s after the drop. All
  ten nodes were back 7 s later.
- **TrouBLE refused 1 packet as that link dropped**, as the spike saw at a close.

### The Pager afterward

| After | `blue5.main.hci` | btusb | `blue5` and `pineapd` settings |
| --- | --- | --- | --- |
| A quit from the USB capture | 0 | both interfaces | as before |
| A quit from the Bluetooth capture | 0 | both interfaces | as before |
| `kill -9` during a Bluetooth capture | 0 | both interfaces | as before, within 4 s |

The kill was to the app alone, 40 s into a capture. The helper gave the adapter back about 1 s
later, then `pineapd`'s GPS and bands, and exited. `blue5` was scanning on `hci0` again. The capture
opened clean, with Bluetooth sightings to within 3 s of the kill, and has no end time.

### Nodes judged deaf in the USB capture

Five nodes were power-cycled as deaf on seven 2.4 GHz channels, their weakest frames at -88 to -91
dBm. **They were probably not deaf. The device was parked, among few networks and none weak
enough.**

- **The weak networks were louder, not missing.** Of the 40 that averaged -88 dBm or below in a
  10-minute parked capture the night before, which judged no node deaf, 34 were heard again, about 7
  dB stronger. The device had probably been moved. A deaf node would have missed them.
- **The channels had 551 to 12,081 frames, from few networks.** Six of the seven had 1 to 8.
- **It came back after fresh starts.** In the Bluetooth capture six of the seven heard nothing below
  -91 dBm. Its power-cycle cleared the counts, so no node was judged.
- **One node may have been deaf.** N1 heard down to -95 dBm after its cycle. The other four ran for
  about a minute after theirs, too short to tell.
- **Noise is not enough to explain it.** The noise floor was about 1.5 dB above the night before,
  and the weakest frames 3 to 9 dB, on the five of those channels the same node held in both.

The source is an unlikely cause, since over USB it only reads the daemon, but no capture was run
with it off to show that. #902 proposes judging a node only while the device moves.

### What this does not settle

- **A long capture**, and the battery.
- **A drive.** None is planned: the source is off by default and is not the main use.

## The Pager's Wi-Fi in prefer 6 GHz — bench, 2026-12-28

`[pager] wifi = "prefer-6ghz"` holds `wlan1mon` to 6 GHz, as 6 GHz only did in the bench of
2026-12-17, and takes every band `pineapd` hears. This bench asked whether `wlan0mon`, the MT7628,
adds 2.4 GHz to such a capture. It ran at a desk with a build of this branch from `/tmp`, WiFi
captures with no device, and a GPS receiver on USB-A. The Pager was a client of a 2.4 GHz network
during both captures, on `wlan0cli`, which shares the MT7628 with `wlan0mon`.

| | Ended by Stop, then Exit | Ended by `SIGKILL` |
| --- | --- | --- |
| Length | 10.7 min | 1 min |
| `pineapd` | `--band wlan1mon:6`, `wlan0mon` still `2,5,6` | The same |
| Rows at 2.4 GHz | 69, from 12 BSSIDs | 18, from 10 |
| Rows at 5 GHz | 0 | 0 |
| Rows at 6 GHz | 135, from 15 BSSIDs | 27, from 15 |
| Placed | 204 of 204 | 45 of 45 |
| Given back | 1.7 s after the stop | 2 s after the kill |

- **The two radios divide the bands.** `iw dev wlan1mon info`, sampled 45 times a second apart, was
  on 6 GHz each time, on 41 channels. So every 2.4 GHz row came from `wlan0mon`.
- **2.4 GHz came for the whole capture**, 5 to 7 rows a minute after the first, beside 12 a minute
  at 6 GHz.
- **`wlan0mon` heard little but the connected network's channel.** `wlan0cli` was on 2,462 MHz, and
  56 of the 69 rows were. Over 32 s of recon read each second, the five networks there moved their
  stamps 28 or 29 times each, and none on another 2.4 GHz channel moved at all.
- **One poll failed as the first capture's scan started**, with `EAGAIN`, and the next was answered.
- **Both exits left the Pager as before**: `pineapd`'s command line, its interfaces, `blue5` and
  btusb. Only the `pineapgps` `0` then `1` pair stayed in `uci changes`, as after any capture.

### What holds `wlan0mon` to one channel

`wlan0cli` being up does, connected or not. Recon was read each second for 40 s in each state, with
no capture running and `wlan1mon` on `2,5,6`, which refreshes a network about once in 20 s:

| `wlan0cli` | `wlan0mon`'s channel | Most refreshes of one network, by channel |
| --- | --- | --- |
| Up, not connected, client mode off in the Pager's settings | None reported | 29 on 2,412 MHz, 4 at most on any other |
| Down, by `ip link set wlan0cli down` | All 11 seen in 40 samples | 7 on 2,412, 18 on 2,437, 18 on 2,457, 13 on 2,462 |

- **`pineapd` says so in the system log.** With the interface up, `wlan0mon could not set channel`,
  `Object busy`, and `channel hopping is unavailable until it is removed`. It logged `channel hopping
  re-enabled` in the same second the interface went down.
- **Client mode off in the Pager's settings did not free the radio.** The Pager disconnected and
  `pineapd` hopped again, but within 6 s the interface was back, not connected.
  `wireless.wlan0cli.disabled` still read `0`.
- **Taking the interface down saves nothing.** `pineapd` needs no restart to hop again. A reboot
  brought the interface back, client mode still off, and `pineapd` logged the same refusal a second
  after it set `wlan0mon`'s channels.

### 6 GHz turned off in the Pager's settings

The setting is under Settings → Network → 6 GHz. Off, it took `6` out of every interface's `bands`,
leaving `2,5` and each still enabled. A WiFi capture with no device, in prefer 6 GHz, then ran for 1.1 min:

- **It said so from its first check.** The source reported `SixGhzOff` as the scan started, and the
  Nodes screen and the Summary read `6 GHz off` in yellow.
- **It kept recording**: 39 rows at 2.4 GHz and 57 at 5 GHz, all placed, and none at 6 GHz. The
  helper had no 6 GHz to narrow to, so `wlan1mon` hopped 2.4 and 5 GHz.

### What this does not settle

- **A capture with `wlan0mon` hopping.** The hop was measured with no capture running.
- **A drive**, and a capture beside a device's nodes.
- **The radio turned back on during a capture.** Tests cover the line clearing. The bench did not.
