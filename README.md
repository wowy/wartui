# wartui

A wartui device is a wardriving rig of 10 or 14 Wi-Fi and Bluetooth scanners in one box. wartui
runs it from a laptop, a handheld or a phone.

Wartui runs on Linux and macOS, with the goal being good performance on something as low-powered as
a Raspberry Pi 5 using a microSD card (like the [HackberryPi5](https://github.com/ZitaoTech/HackberryPi5)).
Using an NVMe drive is preferred, but not a requirement. If you're running into poor performance on a microSD card,
please open an [issue](https://github.com/wowy/wartui/issues).
On an Android phone, the Wartui app runs the device over Bluetooth or USB
([§ "On an Android phone"](#on-an-android-phone)).

On a Raspberry Pi 5 or CM5, put a USB 2.0 hub between the Pi and the device. Plugged straight in,
the Pi garbles the device's longer bursts, and a full batch of sightings from a dense area is one
of them: the footer's `garbled` count climbs by the second and batches are `lost`. Measured on
both; `docs/p4-host-uart-findings.md` has the detail.

The UI scales from something as big as a full laptop screen, to the 4" 720x720 display of the HackberryPi5.

| Laptop (138x38)                                                                                                                           | HackberryPi5 (58x26)                                                                                                                                  |
|-------------------------------------------------------------------------------------------------------------------------------------------|-------------------------------------------------------------------------------------------------------------------------------------------------------|
| <img src="docs/images/wartui-laptop.png" alt="The wartui application running in simulator mode on a laptop-sized terminal." width="500"/> | <img src="docs/images/wartui-hackberrypi5.png" alt="The wartui application running in simulator mode on a HackberryPi5-sized terminal." width="400"/> |

## Getting started

### Install wartui

Install a release binary from [the releases page](https://github.com/wowy/wartui/releases):

1. Download `SHA256SUMS` and the `wartui-<target>.tar.gz` for your platform:
   `x86_64-unknown-linux-gnu` (x86_64 Linux), `aarch64-unknown-linux-gnu` (arm64 Linux, such as
   the Raspberry Pi 5) or `aarch64-apple-darwin` (Apple Silicon macOS).
2. Verify the download with `sha256sum -c --ignore-missing SHA256SUMS`, or on macOS
   `shasum -a 256 -c --ignore-missing SHA256SUMS`.
3. Extract it with `tar -xzf wartui-<target>.tar.gz` and put `wartui` on your `PATH`.

To build from source instead:

```sh
cargo install --path crates/wartui
```

For a 32-bit MIPS device, cross-build it instead
([§ "Building for 32-bit MIPS"](crates/wartui/README.md#building-for-32-bit-mips)).

### Your first capture

1. **Power the device through its POWER port.**
2. **Connect its DATA port to the computer.** To go without the cable, run `wartui bluetooth pair`
   within two minutes of powering the device on, then `wartui run --link bluetooth`; wartui
   remembers the link ([§ "The Bluetooth link"](crates/wartui/README.md#the-bluetooth-link)).
3. **Run `wartui run` and read the screen.** A pop-up asks for the scan type first: `wifi`, or
   `wifi + bt`, where one node scans Bluetooth (`--scan wifi` or `--scan wifi-bt` skips it). The
   scan starts once a GPS receiver holds a fix; `Enter` starts it without one. The big numbers are
   the unique access points and Bluetooth devices. Each block is a node, titled by its slot label
   (`N4`): green is fine, and the footer names any fault
   ([§ "Reading the node blocks"](crates/wartui/README.md#reading-the-node-blocks)). `q` stops
   the capture.
4. **Run `wartui export` or `wartui upload`.**

```sh
wartui run      # captures to wartui-2026-10-01-21-30-15.db
wartui export   # writes wartui-2026-10-01-21-30-15.csv.gz beside it
wartui upload   # sends it to WDGWars and WiGLE, after confirming
```

`run` is the default subcommand, so it can be omitted. Each run creates a new
`wartui-YYYY-MM-DD-HH-MM-SS.db` in the working directory, named for the second it started. A
capture holds one run, so `run` refuses a `--db` that exists. `export` reads the newest one; pass
`--db` to pick another.

`q` stops a capture, stops the device's scan and saves the last batch. The database is the
record; `export` can rebuild the CSV at any time, even while a capture is still running.

```sh
wartui ports      # list what is plugged in over USB, and the address of each
wartui status     # check the link and the device's counters
wartui sniff      # print every record the nodes send
wartui reset      # reboot a device that stopped answering
wartui analyze    # summarize a capture, how fast it arrived and what it lost
wartui channels   # read or set the channels the nodes scan
wartui scan start # set the device scanning with no computer attached; `scan stop` idles it
wartui sd format  # erase the device's microSD card and format it FAT32; `sd` shows it
wartui sd-log LOG/ # print the device's log as text, from the card's files
```

### Without a device

The simulator runs fake nodes on a fake clock:

```sh
cargo run -- --sim 3 --lat 37.7749 --lon -122.4194
```

The simulated nodes behave like the firmware: they idle until assigned, ignore a repeated
assignment, dedup what they see, and heartbeat every 5 seconds once assigned.

### On a WiFi Pineapple Pager

`wartui-pager` runs a capture on Hak5's WiFi Pineapple Pager, on its screen and buttons, over USB or
Bluetooth. Each release carries it as a payload, `wartui-pager-payload-vX.Y.Z.tar.gz`.
[Its manual](crates/wartui-pager/README.md) says how to install and run it.

### On an Android phone

Wartui, the Android app, runs a capture from a phone with Android 13 or later, over the device's
Bluetooth link or a USB cable. Each release carries it as `wartui-android-vX.Y.Z-debug.apk`:
check it against `SHA256SUMS`, then install it with `adb install -r` or by opening it on the phone.
[Its manual](android/README.md) covers the tabs, the permissions it asks for and why, and where
captures go.

The APK is signed with the repository's public debug key, so a newer release or any debug build
updates it in place. A release-signed build will not, and uninstalling deletes the app's captures:
share or save the ones to keep first.

## Keeping it up to date

Update the device first, then the nodes, over the same cable or Bluetooth link a capture uses:

```sh
wartui update-device
wartui update-nodes
```

The order matters. A device on another major takes nothing but its update, and an updated device
gives channels only to nodes on its own major and minor. So update the device, then bring the
nodes up to it. A release binary fetches its own release's firmware; a binary built from source
builds the firmware from its checkout. Quit `run` first: both need the device to themselves.

## Keyboard commands

| Key                    | What it does                                                                 |
|------------------------|------------------------------------------------------------------------------|
| `↑` `↓` / `k` `j`      | Move the cursor by a row of node blocks                                      |
| `←` `→` / `h` `l`      | Move the cursor by one block                                                 |
| `c`                    | Open config (settings)                                                       |
| `g`                    | Show GPS diagnostics: fix and satellites                                     |
| `p`                    | Power-cycle the selected node, after asking                                  |
| `u`                    | Upload this capture to WDGWars and WiGLE, after asking                       |
| `q` / `Esc` / `ctrl-c` | Quit: stop the device's scan and commit the last batch                       |

### Picking the scan

| Key                    | What it does                                                     |
|------------------------|------------------------------------------------------------------|
| `↑` `↓` / `k` `j`      | Move between `wifi` and `wifi + bt`                              |
| `Enter`                | Start the capture in the scan type under the cursor              |
| `q` / `Esc` / `ctrl-c` | Quit before anything starts: no capture is made                  |

The pop-up asks before the device is connected and before the capture file exists, and the
type holds until the capture ends. `--scan wifi` or `--scan wifi-bt` skips it. Every other key
does nothing while it is up.

### While waiting for GPS

| Key                    | What it does                                                     |
|------------------------|------------------------------------------------------------------|
| `Space`                | Tick or untick `skip this wait at every launch`; saved at once   |
| `Enter`                | Start this run's scan without a fix                              |
| `g`                    | Show GPS diagnostics: fix and satellites, as on the main screen  |
| `q` / `Esc` / `ctrl-c` | Quit: stop the device's scan and commit the last batch           |

Every other key does nothing while the pop-up is up. `g` opens over it, and closing that shows
the pop-up again if the run still waits.

### In settings (`c`)

| Key                 | What it does                                                                                                                                   |
|---------------------|------------------------------------------------------------------------------------------------------------------------------------------------|
| `↑` `↓` / `k` `j`   | Move between rows                                                                                                                              |
| `←` `→` / `h` `l`   | Change the selected row; the channels, scan plan and sd speed wrap, the fan, sparse nodes and update rate stop at their ends                   |
| Type / paste        | On `wdgwars`, `wigle name` or `wigle token`: enter it (`Backspace`, `ctrl-u` clears)                                                           |
| `Enter` / `→` / `l` | On the `excluded ssids` row: open its page                                                                                                     |
| `Enter`             | On the `format` row: ask to format the SD card, then `y` erases and formats it                                                                 |
| `Enter`             | Apply every row; channels, scan plan, sparse nodes, fan, wardrive esp, sd debug log and sd speed to the device, rest to `wartui.toml`          |
| `Esc` / `q`         | Close without changing anything                                                                                                                |
| `ctrl-c`            | Quit                                                                                                                                           |

On the `excluded ssids` page:

| Key                    | What it does                                                      |
|------------------------|-------------------------------------------------------------------|
| `↑` `↓` / `k` `j`      | Move through the list                                             |
| `a`                    | Start typing an SSID; type or paste it, then `Enter` adds it      |
| `Backspace` / `ctrl-u` | While typing: delete a character, or clear the line               |
| `Esc`                  | While typing: stop without adding                                 |
| `d` / `Delete`         | Remove the selected SSID                                          |
| `Enter`                | Apply and save the list to `wartui.toml`, then return to the rows |
| `Esc` / `q`            | Exit this menu, dropping this page's edits                        |

The device splits the channels across its nodes, and splits them again whenever a node joins or
leaves. `run` starts the device's scan once a GPS receiver holds a fix, and a clean quit stops it;
a run that is killed leaves the device scanning, and the next `run` restarts it clean. No key or
flag assigns channels to a node. The scan type picked at the start only adds Bluetooth to the
scan or leaves it off; the device picks the node and shares that node's channels among the rest.

`u` asks before it uploads to WDGWars and WiGLE, sends each site only what is new since its last
upload, and leaves the capture running.

A node's `channels` line ends in `…` until its heartbeat, every 5 seconds once a node is assigned,
says it holds its share.

Set the channels from settings (`c`) or with `wartui channels`. The device keeps them across its
reboots. The default, `all`, is every channel a node can tune; `us` and `eu` are what the FCC and
ETSI permit ([§ "Choosing channels"](crates/wartui/README.md#choosing-channels)).

At most one node scans Bluetooth, and none does by default. That node scans back to back, does no
Wi-Fi, and its block's `channels` line reads `bluetooth`. Picking `wifi + bt` as the capture
starts, or `--scan wifi-bt`, asks the device for the scan, which it gives to one node once two can
scan. To change the type, quit and start again.

**Node states, GPS, channels, and troubleshooting are in
[`crates/wartui/README.md`](crates/wartui/README.md).**

## Coming Soon!

The 10-node devices have arrived and are currently undergoing testing. So far everything looks great!

<img src="docs/images/10-node-rev-c-empty.jpg" width="800" alt="A green circuit board with sockets for 10 nodes, empty"/>

<img src="docs/images/10-node-rev-c-complete.jpg" width="800" alt="A green circuit board with sockets for 10 nodes, fully populated and with antenna cables connected."/>

## Disclaimers

**Be cool! This project is for fun and maybe some learning along the way.**

This project is meant for _passive_ scanning of Wi-Fi networks and Bluetooth devices. The nodes
only listen: they send no Wi-Fi and scan Bluetooth passively, and they reach the device over wires.
The device sends no Wi-Fi either; its only radio traffic is the Bluetooth link to the computer or
phone running wartui, when you use one.

It is not intended for any malicious or unauthorized use. By using this project, you agree to use it
responsibly and in accordance with all applicable laws and regulations. 

## Inside the device

**Ports**, by their label on the case:

| Label        | What it is                                                                     |
|--------------|--------------------------------------------------------------------------------|
| DATA         | The main board's USB-C, to a computer or a phone                               |
| POWER        | The USB-PD input                                                               |
| QWIIC        | The Qwiic I2C port, for the optional GPS                                       |
| `N1`…`N14`   | A USB-C port per node on each side, its slot label printed underneath          |

**The parts.** The main board is a Waveshare ESP32-P4-WIFI6. Its P4 talks to the computer over
DATA, through the board's CH343 USB-serial chip, drives the nodes and plans their channels. Its C6
radio runs the Bluetooth link, to a computer or a phone. Each node is a XIAO ESP32-C5, for its
5 GHz radio, seated in a slot and wired to the P4 over one of two SPI buses
([`docs/node-bus.md`](docs/node-bus.md) has the pins). The nodes run `firmware/node`, and the main
board runs `firmware/p4-bridge` and `firmware/p4-radio`.

**Optional GPS.** wartui places each sighting with the first of these that holds a recent fix
([§ "Positions"](crates/wartui/README.md#positions)):

1. A receiver on the computer named with `--gps PATH`. It is always read.
2. A u-blox receiver on QWIIC. The device reads it and forwards its sentences, so it works over
   Bluetooth and from a phone too.
3. A receiver on the computer that wartui found by itself. The search stands down while the
   device's receiver is sending sentences, fix or not, so it reads only when QWIIC has none.

`--gps device` reads the receiver on QWIIC alone: wartui opens and searches no port on the
computer.

## Recovering a device

A device arrives flashed. To build one, or recover one:

1. **Set up the main board** with `wartui update-device`, its DATA port plugged into the computer.
   A new P4-WIFI6 needs no wiring: wartui finds the silent board, asks, and sets up both chips, the
   C6 included, in about two minutes.
2. **Flash each node** with `wartui flash-nodes`, its USB-C port (`N1`…`N14`) plugged into the
   computer. It needs `espflash` on `PATH`
   ([§ "Flashing the nodes"](crates/wartui/README.md#flashing-the-nodes)).

After that, every update goes over the DATA cable or Bluetooth ("Keeping it up to date").
[§ "Building or recovering a device"](crates/wartui/README.md#building-or-recovering-a-device)
in the manual has the steps and what to do when one fails.

**When `update-device` says to flash the board by hand**, running it again will not help. Flash
the chip by wire instead, per the manual's [§ "By hand"](crates/wartui/README.md#by-hand): the
P4 with espflash over DATA, or a C6 the setup's loader refuses through the board's header H4.

## Limits

- **Maximum fourteen nodes** (`plan::MAX_NODES`), seven slots on each of the two node buses. The
  P4 drives seven per bus on the 14-node device, and none on a board with no node slots
  ([`docs/node-bus.md`](docs/node-bus.md)).
- **The Bluetooth node sniffs no Wi-Fi.** So the device keeps a lone node on Wi-Fi, and gives
  Bluetooth to one node only once two can scan.
- **Channel 14 is never scanned**, because `esp-radio` can't tune it. It's Japan-only 802.11b, so
  this should rarely matter.
- **No compatibility with earlier versions until 1.0.** Build wartui and flash every board from
  the same tree. wartui and a device on different majors share only the link's frozen core:
  wartui names the device's version and updates it with `wartui update-device`, and captures
  nothing until then. The device assigns no node whose firmware is another major or minor.

## History

**tl;dr - the initial ESP32 firmware and wire format is from JustCallMeKoko's
[ESP32DualBandWardriver](https://github.com/justcallmekoko/ESP32DualBandWardriver) project. Support
his work by [buying real hardware](https://justcallmekokollc.com/)!**

After purchasing a C5 Wardriver from JustCallMeKoko, I started looking into its open firmware. I had
some ideas around reducing interference between nodes by reducing the tx power, and what started
with some lightly modified firmware ended up as an entirely separate project.

I wanted a way to motivate myself to relearn Rust, and a fun little TUI sounded like just the
ticket. I hope you enjoy what I've built, modify it, and share with others!

The device also speaks the Bluetooth protocol of RocketGod's
[WardriveESP](https://rocketgod.dev/WardriveESP/), so the Wardrive Go phone app can read the fleet
as one board. wartui's implementation is its own code, written from WardriveESP's MIT-licensed
protocol document, which is vendored with its license in
[`docs/vendor/wardrive-esp`](docs/vendor/wardrive-esp/README.md).

## Subprojects

| Path                                                     | What it is                                                                                                                     |
|----------------------------------------------------------|--------------------------------------------------------------------------------------------------------------------------------|
| [`crates/wartui`](crates/wartui/README.md)               | The CLI and the [ratatui](https://ratatui.rs/) UI — **view the linked README for the full operator's manual**                  |
| `crates/wartui-core`                                     | Headless fleet engine, SQLite store, position, WiGLE export                                                                    |
| `crates/wartui-app`                                      | The headless app layer a phone binds to: settings and their save path, the `Session`, device ops, the `View`, uploads, updates |
| [`crates/wartui-ffi`](crates/wartui-ffi/README.md)       | The UniFFI library a phone app loads: Kotlin and Swift bindings to `wartui-app`, and their smoke tests                         |
| `crates/wartui-bindgen`                                  | `uniffi-bindgen`, which generates `wartui-ffi`'s Kotlin and Swift                                                              |
| `crates/wartui-desktop`                                  | The desktop's adapters: serial ports, Bluetooth radio, BlueZ pairing, host health, the `wartui.toml` file                      |
| `crates/wartui-bridge`                                   | Host-side link to the device: transport over USB and Bluetooth, what a serial port is, simulator                               |
| `crates/wartui-proto`                                    | `no_std` wire formats and parsers, shared with every firmware                                                                  |
| [`firmware/p4-bridge`](firmware/p4-bridge/README.md)     | The device's P4: the host link, the node buses, the C6 link and the fleet planner                                              |
| [`firmware/p4-radio`](firmware/p4-radio/README.md)       | The board's ESP32-C6: its link to the P4, its updates and the Bluetooth host link                                              |
| [`firmware/node`](firmware/node/README.md)               | The nodes: sniffs, reports, takes assignments                                                                                  |
| [`android`](android/README.md)                           | Wartui, the Android app, and the AAR it builds against                                                                         |
| `tools/beacons`                                          | Turns a monitor-mode capture into fixtures for the beacon parser                                                               |
| `tools/render.py`                                        | Renders the running view as text, for a diff or an agent                                                                       |
| [`assets/DeadBearRacing`](assets/DeadBearRacing/NOTICE.md) | The Dead Bear Racing brand: the bear logo and the wordmark font. Not MIT-licensed: see its notice                            |

Each firmware is its own Cargo workspace, with its own target, toolchain pin, and lockfile. Each
depends on `crates/wartui-proto`, which keeps the ends of every wire consistent. The library crates
have no README; their `//!` module docs hold the detail.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --check

cargo test -p wartui-core --test integration engine::       # one file's tests
cargo test -p wartui-core --test integration engine::engine_ignores_  # tests by name prefix

(cd firmware/node      && cargo clippy --release)
(cd firmware/p4-radio  && cargo clippy --release)
(cd firmware/p4-bridge && cargo clippy --release)
```

`wartui-proto` is `no_std` so every firmware can use it. That's also why the node's beacon parser,
dedup ring, and HCI packets live there: `cargo test --workspace` covers them, and a fix needs no
reflash. `crates/wartui-proto/tests/integration/wire.rs` pins the wire format byte-for-byte
against hand-written vectors, since there is no second implementation to check against.

Use `--log-file` to see transport logs. The view owns the terminal, so without it nothing is
logged.

### Suggested tools

There are two ways to see what the view draws:

- **ratatui's `TestBackend`** draws one frame from a hand-built `Snapshot` and returns the text.
  The tests in `crates/wartui/src/tui/` use it. It is fast, deterministic, and committed, so reach
  for it first. It does not run the event loop, terminal setup, or simulator.
- **[pyte](https://github.com/selectel/pyte)** is a headless VT100 emulator. `tools/render.py` runs
  the real binary on a pty at a chosen size and prints pyte's screen. This covers what `TestBackend`
  can't: the live loop, the layout at a real width, and color.

```sh
sudo dnf install python3-pyte    # or pip install pyte

python3 tools/render.py --cols 120 --rows 30    # wide layout: counts and chart above the node blocks
python3 tools/render.py --cols 80 --rows 24     # narrow layout: scrolling blocks
python3 tools/render.py --keys jc --attrs       # press two keys first, then list what is drawn in color
python3 tools/render.py --device 00:08          # the attached fleet, naming its device
```

The output is text, so it diffs, greps, and is readable by a coding agent without an image. `--keys`
presses keys before the screen is read. The capture goes to a temporary database, deleted on exit,
unless `--db` names one to keep. Settings go to an empty temporary `wartui.toml` the same way, so a
render never touches your own, and a `--device` render runs the fleet on default settings. A bare
`--device` sweeps for the board because it has none remembered; name the device to avoid opening
other boards.

`--device` renders the attached boards instead of the simulator, optionally naming which one is
the device.
 A real node's share shows as held only on its next heartbeat, up to 5 s later, so
`--after` and `--settle` default to much longer waits than the simulator. Read any sooner, a share
not yet adopted shows as pending.

The Pager's screens are pixels, not text:

- **`crates/wartui-pager/examples/render.rs`** draws every Pager screen from the crate's test
  fixtures, through the device's own painter onto pagerctl's fake backend, and writes a PNG per
  screen. It never opens a Pager.

```sh
cargo run -p wartui-pager --example render -- OUT_DIR
```
