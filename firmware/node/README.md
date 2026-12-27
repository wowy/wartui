# wartui node firmware

A wardriving node. It listens on one channel at a time and reports every access point it hasn't
reported lately. It takes its share of the channel pool from the device's P4, which plans the fleet,
and reports everything to `wartui` on a laptop behind it.

It replaces the vendor firmware at
[ESP32DualBandWardriver](https://github.com/justcallmekoko/ESP32DualBandWardriver) rather than
porting it. The web interface, SD card, display, buttons, fuel gauge, GPS, geofencing, uploads, and
dock mode don't come across. A node in this fleet has no use for any of them.

It shares no wire format with the vendor firmware either. It sends no Wi-Fi of its own: it is a node
on the P4's SPI bus, and that bus carries everything it says and hears.
[`docs/node-bus.md`](../../docs/node-bus.md) has the pins, and
[`crates/wartui-proto/src/bus/mod.rs`](../../crates/wartui-proto/src/bus/mod.rs) the framing. Each
transfer carries records, one message each:

| Message        | Direction   | Body                    |
|----------------|-------------|-------------------------|
| Heartbeat      | Node → P4   | 63 bytes                |
| Sighting batch | Node → P4   | Up to 1024 bytes        |
| Panic          | Node → P4   | 6 to 246 bytes          |
| Assign         | P4 → node   | 8 bytes                 |
| Stop           | P4 → node   | Empty                   |

- **Heartbeat**: every 5 s once assigned, every second until then. Fire-and-forget: a newer one
  replaces one the P4 has not clocked. Its body opens with a 5-byte prefix: the firmware version
  (major, minor, patch), the board and the capability flags. Then come the node's station MAC, a
  counter of completed sweeps (scans, on the Bluetooth node), the epoch of the assignment held or
  0, running counts of Wi-Fi and BLE sightings turned away by a full buffer, the reset cause, the
  chip's 3.3 V rail and die temperature, less its eFuse calibration, one byte each, and the bytes free in its heap, in use, and
  most in use since boot. Last come its own counts of the bus since boot: transfers from the P4
  that failed their checks or skipped a seq, flights it dropped, heartbeats replaced, records
  resent or given up on, and the longest interrupt handler run and DMA settle in µs.
- **Sighting batch**: sent at the end of each dwell or scan, and acknowledged by the P4. A 3-byte
  header, then one 12-plus-SSID record per newly seen BSSID or advertiser, packed to fill 1024
  bytes. A BLE record's SSID is the advertiser's name, when it sent one. A record's trailer carries
  a Passpoint network's roaming consortium identifiers, when there are any, or a BLE advertiser's
  address type and connectable flag, then its manufacturer identifier when it sent one.
- **Panic**: the text of the panic that ended the last boot, once, after the reset. The panic
  handler keeps it in RTC memory (`wartui_firmware::last_panic`), and the next boot sends it
  behind a heartbeat once the P4 is clocking its slot, acknowledged by the P4 and retried until
  it is, at most once every 30 s after a failed try, since each try blocks the scan loop. The MAC, then up to 240 bytes of `{file}:{line}:{column}: {message}`.
- **Listen**: what the radio received on each channel since the last one, sent behind a heartbeat
  once the P4 is clocking its slot and acknowledged by the P4. Each dwell counts every frame
  received, whatever its type, the beacons and probe responses among them, the weakest RSSI and
  the noise floor, and the node adds them up per channel. It is best-effort: a failed try's record
  can still reach the host later, so the node drops the counts either way rather than count a
  dwell twice, and waits 30 s before the next try. The host keeps them as `listen` rows, to find
  a channel a node is deaf on.
- **Recalibrated**: the answer to `Recalibrate`: the MAC, whether the receiver calibrated or why not,
  and how long it took. Acknowledged by the P4, and dropped if it is not.
- **Assign**: the assignment.
- **Stop**: drops the assignment and empties the dedup ring. The node idles at epoch 0, as at
  boot, and adopts the next assignment whatever its epoch.
- **Recalibrate**: the host's request that the node calibrate its receiver again.

It also takes an image over the bus, in the update records:

| Message        | Direction   | Body              |
|----------------|-------------|-------------------|
| Update begin   | P4 → node   | 41 bytes          |
| Update chunk   | P4 → node   | 6 to 1029 bytes   |
| Update commit  | P4 → node   | 1 byte            |
| Update abort   | P4 → node   | 1 byte            |
| Update confirm | P4 → node   | Empty             |
| Update status  | Node → P4   | 6 bytes           |

A chunk carries up to 1024 bytes of image. § "Over-the-air updates" has the rest.

## What it does differently

**It listens instead of scanning.** It parks the radio and reads beacons and probe responses. So it
never transmits while looking, including on the DFS channels, where the rules say listen and don't
speak.

**It transmits no Wi-Fi, not even an acknowledgment.** Everything it says goes over the node bus.
A Wi-Fi radio acknowledges a frame sent to its address in hardware, with no software involved, so
sending nothing is not enough. `src/silence.rs` keeps the radio from answering:

- Wi-Fi runs with no interface (`WIFI_MODE_NULL`), so there is no address to answer for.
- `esp-radio` always starts a station first. The linker replaces the two driver functions that
  would let it answer, so the node is silent from boot.
- Transmit power is capped at 2 dBm, the lowest `set_max_tx_power` accepts, which also bounds what
  the hardware could answer with.

**It scans nothing unless it can prove that.** The node reads the radio's address filters back
before every dwell and every Bluetooth scan. If a step above fails or a filter is on, it turns its
radio off until it restarts. It then idles: it heartbeats every second with `;radio-off`, services
the bus and takes updates, but takes no assignment, and sends no rail or die reading, since both
need the radio up. The P4 gives its channels to the others, and the host shows it as `radio off`.
[`docs/node-silence-findings.md`](../../docs/node-silence-findings.md) has the measurements.

**It calibrates its receiver twice, and again when the host asks.** The radio calibrates the
receiver as it starts, and a node starting beside another can get it wrong. It then misses weak
frames on most channels until it is calibrated again. So every node does it again once, 10 s after
its own boot, between dwells or Bluetooth scans. It takes about 36 ms. The P4 powers the nodes 500
ms apart, so they also calibrate that far apart. The Bluetooth node holds its next scan to be on
time. A node being updated when it is due skips it for that boot, since every node's update can end
at once, and so does a node with its radio off. The console says how long it took, or that it did
not run.

A run asks a node it finds deaf on a channel to calibrate once more. The node does it in the same
place, between dwells or Bluetooth scans, and answers with the result. A request that comes before
the boot's own calibration waits for it and takes its result. One that comes during an update, or
with the radio off, is refused at once.

`src/calibrate.rs` has the reasoning, and
[`docs/deaf-calibration-findings.md`](../../docs/deaf-calibration-findings.md) the measurements.

Listening also makes the rest possible. A node holds `WifiController::sniffer()` for the life of
the program, and owns the channel: it parks where it chooses. A scan from `scan_async` hops channels on its own schedule,
sends probe requests unless asked to be passive, and returns an `AccessPointInfo` per network with
no element bodies, so no roaming consortium trailer. The promiscuous callback sees each beacon
whole.

**It never waits on a channel to be heard.** Everything goes over the node bus, so the node hops
from dwell to dwell. Between dwells it reports what it heard and takes whatever the P4 has sent,
an assignment included. It heartbeats every 5 seconds from wherever it is.

**An unassigned node waits rather than sweeping.** It services the bus and heartbeats every second
until told what to scan, whether it has just booted or has been stopped. It **collects nothing
until then**. A scanning device answers the first heartbeat, so the wait lasts a single beat. That
is the intended trade, and explains where the first second of a capture went. A device whose scan
is stopped sends nothing, and the node idles until the scan starts.

**The node given the Bluetooth scan sweeps nothing.** It is dealt no channels and runs one scan
after another, back to back.
§ "Bluetooth is a whole node's job" has the rest.

**It forgets what it has reported in two cases.** An assignment that changes its channels or its
Bluetooth flag empties the dedup ring, because the entries describe a neighborhood it no longer
listens to. So does a stop, which also drops the assignment.
`crates/wartui-proto/src/dedup.rs` has the reasoning.

**It says what it is, and what it holds, in every heartbeat.** One byte is the epoch of the
assignment adopted, or 0 for none. That is how the P4 and the host tell adoption from a bus
ack without asking the node's own console. The five-byte prefix is the firmware version, the
board and a flags byte, shown by the host as:

```
0.1.0;5g
```

That is the firmware version, then `5g` for the C5's radio. The board byte is 1 for an ESP32-C5.
Flag bit 1 marks an image on trial, shown as `;trial`, and bit 2 a radio that is off, shown as
`;radio-off`.
Bluetooth isn't a capability. Every node can scan it, and the P4's `ASSIGN_FLAG_BLE` decides
whether one does, off at every boot.

The P4 deals no channels to a node until it has heard this. Every heartbeat carries it, not only
the first, because one sent once is lost to a dropped beat.

## Building and flashing

```sh
cargo run --release
```

To flash every attached ESP32-C5 at once, and never the device, run `wartui flash-nodes` from the
host. [`crates/wartui/README.md`](../../crates/wartui/README.md) § "Flashing the nodes" has how it
picks boards.

Each `esp-*` dependency that takes a chip feature names the C5, the only chip. The C5 is dual
band and gets `BandMode::Auto`. It is RISC-V and builds on stable.

Diagnostics go out over USB serial-JTAG. The cargo runner is
`espflash flash --monitor --partition-table partitions.csv --erase-parts otadata` with no `--chip`,
so espflash detects the part. Run it from this directory, since the table's path is relative. Unlike
the P4's runner, which has no monitor, this one keeps it, because nothing but diagnostics goes
down that pipe.

A node with no monitor attached drops diagnostics rather than stalling mid-sweep. It waits 10 ms for
the host to take a packet, then drops the rest of that line, and every later line at once until the
host reads again. `src/console.rs` has the reasoning.

The runner loads espflash's flasher stub, which `--erase-parts` needs. Some C5 boards hang on the
stub until they are unplugged. Flash one of those with `wartui flash-nodes`, which builds this
directory and loads no stub, then watch it with `espflash monitor --no-stub`.

Every node can scan Bluetooth. It does so only if the P4 sets the flag, and a node that does
scans nothing else.

## Versioning

`version` in `Cargo.toml` is bumped on every firmware change. Before 1.0, a minor bump may change
the wire and a patch bump may not. `wartui_proto::bus::NODE_VERSION` mirrors it, and a test in
`crates/wartui-proto/tests/integration/version.rs` fails when the two differ. The host drives a
node on its own major and minor at any patch, and so does the P4's planner. The host shows a
node on an older major or minor as `needs update`, and one on a newer as `newer firmware`, and
the P4 assigns neither.

The heartbeat's prefix and the MAC after it, and the update records, are part of the bus's frozen
core ([`crates/wartui-proto/src/bus/mod.rs`](../../crates/wartui-proto/src/bus/mod.rs)
`//!`), so a host finds and updates a node on any version.

The app descriptor carries the version and a project name for the board: `wartui-node-esp32c5`.

## Flash layout

`partitions.csv` needs 4 MB of flash:

| Name     | Type | SubType   | Offset   | Size     |
|----------|------|-----------|----------|----------|
| nvs      | data | nvs       | 0x9000   | 0x4000   |
| otadata  | data | ota       | 0xd000   | 0x2000   |
| phy_init | data | phy       | 0xf000   | 0x1000   |
| ota_0    | app  | ota_0     | 0x10000  | 0x1E0000 |
| ota_1    | app  | ota_1     | 0x1F0000 | 0x1E0000 |
| trial    | data | undefined | 0x3D0000 | 0x1000   |

There is no factory slot. Two app slots of 1920 KiB each leave no room for a third on 4 MB, and the
app is about 880 KB. With `otadata` erased, the bootloader boots `ota_0`, which is where a USB flash
puts the app. Both USB paths erase `otadata`: `wartui flash-nodes` after writing each node, and the
cargo runner with `--erase-parts otadata`. So an earlier over-the-air update cannot leave the
bootloader pointing at the other slot. `trial` counts an updated image's unconfirmed boots. The
firmware finds it by its subtype, `undefined`, because espflash 4.7 fails on a numeric data subtype
it has no name for.

The cargo runner, `wartui flash-nodes` and the release images all use this table. An update over
the bus writes only an app slot, so a node keeps the table of its last wired flash, and every later
image keeps to it ([`crates/wartui-proto/src/bus/mod.rs`](../../crates/wartui-proto/src/bus/mod.rs)
`//!`, the frozen core).

## Over-the-air updates

`wartui_proto::ota::Receiver` decides what to write and checks the hash. `wartui_firmware::ota`
(`firmware/common/src/ota.rs`, shared with the device's C6) gives it the flash: the app slot
that is not booted, found in the partition table at boot. `src/ota.rs` hands it the bus's update
records. `wartui update-nodes` is the
host's side (`crates/wartui/README.md` § "Updating over the air"). The update records are frozen
([`crates/wartui-proto/src/bus/mod.rs`](../../crates/wartui-proto/src/bus/mod.rs) `//!`), so any
later wartui can update this build.

**Update mode.** An update begin the receiver accepts puts the node in update mode:

- sniffing nothing and scanning no Bluetooth;
- servicing the bus throughout, and answering each update record with a status;
- heartbeating every second, so the host sees it alive.

The node keeps its assignment throughout and returns to it when the session ends. An abort ends
it at once. So does 30 s without an update record, which also drops the session.

A node whose table has no `trial` sector refuses every begin with `FlashError`, so it never runs
an update untrialed.

**The `trial` sector decides.** The bootloader has no rollback and reads no image state, so the
node does it. The sector records which slot is on trial and how many times it has booted: an
armed record naming the slot, then one cleared bit per boot. Clearing a bit needs no erase and
survives the power cuts these nodes see routinely, which RTC memory does not. The node also writes
the `otadata` states (`New`, `PendingVerify`, `Valid`, `Aborted`) but never decides from them. The
sector's layout is `wartui_proto::ota::trial`, unit-tested there and frozen with the bus's core,
since one image writes it and the next reads it.

Each step's flash writes come in an order a power cut cannot turn into an untrialed image:

| Step     | Writes, in order                                                                 |
|----------|----------------------------------------------------------------------------------|
| Install  | erase `trial`; arm it for the new slot; select the new slot; `New`; reboot       |
| Trial    | `PendingVerify`; clear one count bit; set the heartbeat's trial flag             |
| Rollback | `Aborted`; select the other slot; erase `trial`; reboot                          |
| Confirm  | `Valid`; erase `trial`; clear the trial flag                                     |

**The switch.** A commit whose hash matches sends `Verified` and installs. Before selecting the new
slot, the node points `otadata` at the running one if it names another. A USB flash leaves
`otadata` erased, and that step leaves the entry a rollback returns to. If the install fails
before the new slot is selected, the node stays on the running image, sends `FlashError` once and
drops the session, so a re-sent begin starts afresh.

**Trial boots.** A boot armed for the booted slot is a trial. One armed for the other slot is left
over from an interrupted install or rollback, and is erased. With `otadata` erased, the node was
flashed over USB and nothing is on trial.

**Rollback.** The third trial boot rolls back, and so does a trial boot the node cannot count.
Three, not one, because a USB-C PD supply can reset a node once at startup. There is no watchdog,
so a hung image rolls back too: each power cycle counts a boot. A power cut mid-rollback leaves
the sector armed and over the count, so the next boot rolls back again.

**Confirmation.** The first record from the P4 the node decodes confirms the image: assign,
stop, update confirm, or any update record. A confirmed image is one that has heard the P4
over the bus, which is the whole test. A device whose scan is stopped sends an idle node nothing,
so there the update's own confirm, or the scan starting, is what confirms it. An update record
confirms before the receiver sees it, because an update taken on trial would write over the only
slot known to work.

## The regulatory domain is set here

`esp-radio` defaults `country_info` to `01`, world safe mode, with 802.11d on, and the driver
refuses every channel outside the country's entry in ESP-IDF's regulatory table. `src/main.rs`
passes **`CA` with 802.11d off**. This is not a preference.

- **`CA`** lists 2.4 GHz 1–13 and 5 GHz 36–64, 100–144, 149–165 and 173–177 in that table. `US`
  lists 2.4 GHz 1–11 only, so it would cost 12 and 13 every sweep, and `01` lists fewer still.
- **802.11d off** keeps the country fixed. With it on, a beacon's country element could replace
  `CA`. The node never associates, so nothing it hears should change what it sweeps.

The host can't tell a channel the driver refused from one with nothing on it, so the country is
set here rather than left to the default.

Otherwise, channel limits belong to the controller, not here. The node sends no Wi-Fi, so where it
dwells is a coverage decision rather than a legal one. This firmware gates nothing: it parks on
whatever it is dealt and reports a refusal.

Two channels in `SCAN_CHANNELS` are outside `CA`'s entry: **channel 14** and **169**. The refusal
is the driver's, so the firmware still attempts them. No channel pool contains 14. A node reports a
refusal only on a serial console nobody is watching, so a fleet given a refused channel wastes a
dwell every sweep and the host never notices. [`docs/phase-1-findings.md`](../../docs/phase-1-findings.md)
has the earlier measurements and reading of the driver.

## Bluetooth is a whole node's job

**At most one node scans, and the P4 decides which.** Bit 0 of the assignment's flags byte
carries it, clear at every boot on every build. Bluetooth scanning is always compiled in; the flag
decides whether it runs. The assignment that sets it carries **no channels**, by design. An empty
mask with the flag means "Bluetooth is all of it". An empty mask without the flag is the one thing
the P4 never sends, and this firmware treats it as never having been told anything.

The two radios share one 2.4 GHz antenna, and a Bluetooth controller left free takes it whenever
the node is otherwise idle ([`docs/phase-0-findings.md`](../../docs/phase-0-findings.md),
[`docs/phase-2-findings.md`](../../docs/phase-2-findings.md)). A node with no sweep has nothing to
hand the antenna back to, so the conflict is arranged away rather than scheduled around. That costs
one node's Wi-Fi coverage. Whether a node scans it is the operator's choice of scan, and which
node is the P4's pick, never a property of the binary on the board.

Scans run back to back: the controller off, the new advertisers reported, and straight into the next
scan, with no deadline of its own. A `node::ASSIGNED_BEAT_MS` timer runs alongside, independent of
the scan cadence. When it comes due, the node sends a heartbeat between two scans. A const-assert
beside `SCAN_MS` in `src/ble.rs` keeps a scan shorter than that timer, so the timer is always
checked between scans.

Two things keep the antenna where it belongs:

- The controller is told `HCI_LE_Set_Scan_Enable(0)` at the end of every scan, not just waited on.
  An initialized host stack left behind a finished scan can keep the radio.
- The node sniffs no Wi-Fi while it holds the scan, so the scan is the only thing that takes the
  antenna.

The scan needs Wi-Fi awake. The two share one radio, and with it asleep the controller acknowledges
every command and hears nothing. `esp-radio` lets a station that never associates sleep by default
whenever promiscuous mode is off, and the node holding the scan sniffs nothing. `src/main.rs` turns
that disconnected power management off
([`docs/bluetooth-scan-findings.md`](../../docs/bluetooth-scan-findings.md)). Only a station starts
it, and the node runs none past start-up, but `esp-radio` starts one first.

The controller comes up at boot on every build, unless the node's radio is off. Initializing a
radio between two dwells is exactly the kind of surprise this firmware exists to avoid. It is
initialized and never enabled: `HCI_LE_Set_Scan_Enable` is only ever sent from inside a scan. If the controller won't
start, a node handed the scan idles, sniffs nothing, and says so on its own console. The host can't
tell, since capabilities carry no Bluetooth bit to withhold. A controller that refuses a command is
named on the console, and the node scans anyway.

There is no host stack. `esp-radio` exposes the controller as a raw HCI pipe. This firmware wants
only what a passive scan's advertising reports carry: an address and its type, a signal strength,
whether the advertisement is connectable, and a name and manufacturer identifier when an advertiser
offers them. So
the four commands and two events live in `wartui_proto::hci`, where they are unit-tested, and
`src/ble.rs` is only the conversation.

## What is testable

Almost none of the interesting logic is in this crate. The 802.11 beacon and RSN/WPA element
parser, the sighting encoder, the dedup ring, and the HCI packets all live in `wartui-proto`, on the
other side of the path dependency. A `no_std` binary for `riscv32imac` can't run a test, and a
misread information element found by reflashing is found expensively.

```sh
cargo test -p wartui-proto            # from the repository root
```

`crates/wartui-proto/tests/integration/beacon.rs` assembles frames to exercise the
classification ladder. `tests/beacon_vectors.txt` holds ninety-one real ones, seeded by
`tools/beacons/extract.py` from a monitor-mode capture.

**That extractor scrubs, by default.** A capture of the air around you is a geolocation
fingerprint:

- BSSIDs are what WiGLE and the phone vendors build their location databases on.
- SSIDs carry surnames and house numbers.
- WPS elements carry device names and serials.
- A probe response is addressed to a real client nearby.

So the extractor rewrites:

- addresses, to synthetic ones;
- SSIDs, to `ap-NNN` padded to the real one's length;
- the contents of every element the parser doesn't read.

Every tag and length stays at its original offset. The SSID length and the DS Parameter Set, RSN,
HT Operation, WPA, and Roaming Consortium elements arrive untouched, which is all that is being
tested. `--raw` turns scrubbing off for a fixture you keep to yourself. Its output doesn't belong in
a repository.

## Bench check

Run this before merging a change to the node's radio start-up, `src/calibrate.rs`, `src/ble.rs` or
an `esp-*` version.
No CI job can check it: a Bluetooth scan whose radio sleeps succeeds at every command.

On a fleet of at least two nodes:

```sh
wartui scan start --bluetooth
wartui status                   # its `bluetooth` line names the node holding the scan
wartui sniff                    # 30 s, then ctrl-c
wartui scan stop
```

Expect `ble` sightings from the slot `status` named, beside `wifi` sightings from the others. A
holder that hears nothing in ten scans in a row prints `ble: no advertising events in N scans` on
its own console.

## Two things that are easy to get wrong

**Setting the channel is not `set_channel` alone.** With no associated interface, the
channel doesn't stick unless promiscuous mode is on across the change. `radio::park` does that on
every hop. A node whose channel silently didn't change would report the right access points against
the wrong frequency.

**The promiscuous callback runs in the Wi-Fi driver's task, on a buffer that dies when it returns.**
It can't capture state, because `set_receive_cb` takes a bare `fn`, and it can't block. So it
rejects non-management frames before touching a lock, parses what it needs into a fixed-size
`Sighting`, and leaves it in a `static` buffer for the main loop. It also drops an access point
already pending. One beacons roughly ten times in a 125 ms dwell. Without the check, the buffer
would fill with copies of the loudest network and drop the ones not yet seen.

## Dependency versions

Same set as the device's C6, pinned by the same thing. See
[`firmware/p4-radio/README.md`](../p4-radio/README.md#dependency-versions).

`build.rs` fails the build on any `esp-wifi-sys-esp32c5` but 0.4.0. `src/calibrate.rs` writes to that
version's PHY library by offset, so check it against a new one first.

The console adds nothing to that set. It prints through `esp-hal`'s own USB Serial/JTAG driver
(`src/console.rs`), with no logging crate.

Updates write flash through `esp-hal`'s own flash driver, by way of `esp-bootloader-esp-idf`'s
partition regions (`firmware/common/src/ota.rs`). The driver holds interrupts off across each flash
operation, through the same `esp-sync`.
