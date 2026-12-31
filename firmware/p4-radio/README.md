# wartui P4 radio firmware

The C6 half of the wartui device. On a Waveshare ESP32-P4-WIFI6, the on-board ESP32-C6 runs this
firmware: it carries the host link to a Bluetooth central ([below](#bluetooth-host-link)), and
holds the UART link to the P4, answers the P4's status poll, sends its lines and takes its own
updates. It talks to the P4 over UART1, with DMA and hardware flow control, on the board's SDIO
traces ([wiring](../p4-bridge/README.md#the-link-to-the-c6)). It never talks USB; the P4 owns the
host link and the node buses. The build-time settings are in `src/config.rs`.

```sh
cargo build --release
```

## Bluetooth host link

The C6 runs TrouBLE 0.8 as a GATT peripheral over `esp-radio`'s controller (`src/ble.rs`). It
advertises the `wartui_proto::ble` service and the device's id, its last two octets, with the name
`wartui XX:YY` in its scan response. The advertisement also lists the UUID `0x5750` while the P4's
pairing window is open. That set advertises from its own static random address, made
from the device's MAC, because a phone that has linked reconnects by address. It notifies the P4's
host stream on Up and forwards what a central writes on Down. Beside it sits the WardriveESP
service, which a phone app reads with no pairing while the P4 admits phones; that service's pair
is then a second advertising set beside the first, and while a central is connected the C6
advertises the WardriveESP status beacon.

- **A phone reads the WardriveESP stream with no bond**, while the P4 admits phones
  ([`docs/wardrive-esp.md`](../../docs/wardrive-esp.md)). A central reads one stream, the first
  it subscribes to, and the other's subscription is refused. The phone's stream is the same ring
  and credit, framed: one DATA frame a line, each ACK first. Its commands go to the P4 as their
  own record. The C6 sends no Security Request, which a phone would answer with a pairing prompt:
  a host starts its own pairing. It drops a linked phone once phones are not admitted.
- **Only a bonded, encrypted central reaches the host stream.** It pairs by LE Secure Connections Just
  Works, inside the P4's pairing window. The P4 keeps the bonds and sends them down after each
  hello and every 5 s; the C6 keeps no flash state. A change to them stops the advertisement while
  TrouBLE loads them, and a connected central whose bond the P4 dropped is disconnected. So is a
  bonded central that stays unsubscribed for 30 s, so none holds the one connection idle.
  `src/ble.rs` has the rules.
- **The C6 asks for the 2M PHY and data length 251** once a bond resumes or a pairing completes,
  or once a phone reads its stream.
- **The stream is credited by position.** The C6 holds up to `HOST_WINDOW_BYTES` of it, and its
  credit is the stream offset it is done up to, in the P4's offsets. A lost P4 packet costs its
  frames and not the window, and a restart of either chip cannot skew it
  (`wartui_proto::radio_link::Inflow`). The credit is repeated every second while a central is
  subscribed, so a lost one never shuts the window.
- **A central ends each write group with a write request**, which the C6 answers once it has
  forwarded the write, so a central never overruns TrouBLE's queue of 8.
- **A Bluetooth host that stops restarts the C6**, and the next boot reports the reason.
- **Its counters ride on each `RadioStatus`:** pairings, failed pairings, centrals disconnected
  for holding no bond (a cleared one included), the last disconnect reason, resynced and dropped
  bytes, the PHY and the interval.
- **It reports its own health every 10 s** as `Up::Health`, once its Bluetooth controller has
  started: its die temperature, less its eFuse calibration, and 3.3 V rail, read through the PHY, and its heap in use, free and
  at its high-water mark. The P4 puts the latest in every `Status`. The rail read borrows the PBUS
  for a moment while connection events run, so check a change near it on the bench against
  `dropped_writes`, `resynced_bytes` and disconnects.
- **The heap is 96 KB:** 64 KB of reclaimed bootloader RAM and 32 KB more. The Bluetooth controller
  and the scheduler under it are all that allocate.

TrouBLE's packet pool is 251 bytes (`TROUBLE_HOST_DEFAULT_PACKET_POOL_MTU` in
`.cargo/config.toml`), so the ATT MTU is 247 (`wartui_proto::ble::ATT_MTU`). A full notification
then fills one link-layer packet, and a larger pool is slower, since each is split on air
([`ble-host-link-findings.md`](../../docs/ble-host-link-findings.md#the-packet-pool-at-251)).

Two things about esp-radio bear on that size:

- **A notification must fit one ACL packet.** esp-radio 1.0.0-rc.0's `send_packet` zeroes the high
  byte of every outgoing ACL header, which marks every ACL fragment as a start, so a central drops
  a fragmented notification and the stream stalls
  ([`c6-ble-host-findings.md`](../../docs/c6-ble-host-findings.md#workarounds-a-production-build-needs)).
  A pool of at most 251 bytes keeps every notification in one.
- **Never use an esp-radio older than 1.0.0-rc.0 with this pool.** The controller hands over a
  received ACL packet of 193 to 198 bytes, its 4-byte header included, as a chain of buffers. rc.0
  copies the whole chain (esp-rs/esp-hal#6799). An older one passes on the first buffer alone,
  which stops TrouBLE's host and restarts the C6
  ([`ble-host-link-findings.md`](../../docs/ble-host-link-findings.md#the-host-stop-found)).

Build from this directory, whose `.cargo/config.toml` sizes the pool; `src/ble.rs` fails the
build when the pool and the MTU disagree.

The central picks the connection interval unless the build names one.
`WARTUI_RADIO_CONN_INTERVAL_MS=7.5-15 cargo build --release` asks for 7.5 to 15 ms, with
latency 0 and a 4 s supervision timeout, over L2CAP. Each bound is a multiple of 1.25 ms from
7.5 ms, under 2 s. A central that refuses changes nothing. An iOS central wants a minimum of at
least 15 ms (`src/config.rs`).

The controller answers a central's own parameter request, and the host never sees it:
`trouble-host`'s `connection-params-update` stays off, by choice. With it on the controller
waits for the host's answer to every request, and the host has three ways to miss one:

- TrouBLE drops a request for a connection it has yet to accept, and the C6 stops polling the
  accept while it refreshes an advertisement;
- TrouBLE drops an event that finds a connection's queue full, and the queue holds 2;
- TrouBLE's `accept` issues an LE Connection Update before its reply, which NimBLE's open link
  layer answers with LMP Collision on a peripheral, and TrouBLE then refuses the central.

An unanswered request ends the link at the link layer's 40 s timeout. All three are read from
the sources and none is measured. The feature buys only the C6's interval request taking the
link layer's procedure before L2CAP.

The C6 keeps its last panic's text in RTC memory across the reset
(`wartui_firmware::last_panic`), and sends it to the P4 as `Error` lines once the link is up
(`src/last_panic.rs`).

## Boards

This firmware runs on the C6 of the Waveshare ESP32-P4-WIFI6, an ESP32-C6-MINI-1-N4 with 4 MB of
flash.

## First flash

A new P4-WIFI6 needs no wiring. `wartui update-device` sets it up over the DATA port's cable
(`crates/wartui/README.md` § "Building or recovering a device"). The P4 pushes the C6 a loader
([`firmware/c6-loader`](../c6-loader/README.md)) through the ESP-Hosted OTA that the C6 ships
with, and the loader writes this firmware, its bootloader and its table. After that, every update
reaches the C6 through the P4: the P4 image carries this one (see [Updates](#updates)).

### By header H4

The header is the fallback for a C6 the loader refuses, a setup that failed, and a board whose C6
has no ESP-Hosted. The C6 is flashed through H4 with a USB-to-TTL adapter. H4 carries IO9, GND,
RXD and TXD.

1. With the board unpowered, jumper IO9 to GND, so the C6 boots into its download mode.
2. Hold the P4's BOOT button while powering the board, so the P4 stays in download mode and
   quiet.
3. Run, with the adapter's port:
   `cargo run --release -- --port <adapter>`
   (the runner is `espflash flash --before no-reset --after no-reset --partition-table
   partitions.csv --erase-parts otadata`; no reset line may toggle).
4. Remove the jumper, then power-cycle the board so both chips run.

The P4 firmware is flashed as in [`firmware/p4-bridge`](../p4-bridge/README.md#first-flash).

A C6 not running this link cannot hear the P4, which reports "the radio coprocessor is not
answering". Flash it as above, and every update after that reaches it over the link.

## Updates

`partitions.csv` is the node's table: two 1.9 MB app slots, `ota_0` and `ota_1`, and a `trial`
sector. The flash half is the node's too (`firmware/common/src/ota.rs`).

1. Every hello carries the SHA-256 digest espflash appends to the booted image.
2. When it differs from the image the P4 carries, the P4 sends that image over the UART link. The
   C6 writes it into the slot it is not running, checks its hash, switches slots and reboots.
3. The new image boots on trial. It is confirmed once it has heard the P4's hello and its
   Bluetooth host has started advertising. A C6 update reaches a Bluetooth-only host through
   Bluetooth, so an image whose Bluetooth never comes up must not strand that host. Such an
   image restarts itself when it has not advertised 30 s after boot.
4. A trial image that is never confirmed is rolled back on its third boot. Without a watchdog, a
   hung image counts boots through the P4, which resets the C6 when no hello follows the
   install.

The runner erases `otadata`, so a wired flash always boots `ota_0`, where it writes the app.
It also names the flash mode, frequency and size (DIO, 40 MHz, 4 MB), as the P4's build does
when it saves the bundled image. They sit in the header the digest covers, so a C6 flashed by
wire from the same tree carries the bundled digest and is not reflashed.

## Build-time settings

Each is read at build time from an environment variable, so a bench run changes it with a
rebuild, for example `WARTUI_RADIO_UP_QUEUE_BYTES=16384 cargo build --release`. The P4's build
passes both through to the image it bundles. `wartui status` reports the queue's high-water mark
as `radio-up`.

| Variable | Default | Sets |
| --- | --- | --- |
| `WARTUI_RADIO_UP_QUEUE_BYTES` | 8192 | the C6's lines, status and Bluetooth messages waiting for a packet to the P4; a full queue evicts the oldest |
| `WARTUI_RADIO_CONN_INTERVAL_MS` | unset: the central's | the connection interval the C6 asks a central for, `MIN-MAX` in ms ([above](#bluetooth-host-link)) |

## Dependency versions

`esp-radio 1.0.0-rc.0`, the node's, requires `esp-hal = "~1.3.0"`, and that one requirement
fixes the whole family. `esp-rtos` 0.5 and `esp-bootloader-esp-idf` 0.7 require the same. It holds
the family in two ways:

- **Walled:** `esp-hal` and `esp-rtos`. Cargo enforces this one.
- **Resolves, but doubles:** `esp-alloc`, the `esp-wifi-sys-*` bindings, `esp-sync`, and
  `esp-metadata-generated`.

This firmware links the node's `esp-radio`, with `ble` alone, and the node's `esp-alloc`. The P4's
has no `esp-radio` of its own. All three link the same `esp-hal`, `esp-rtos`, `esp-sync` and
`esp-metadata-generated`. Keep that true: the three share `wartui-proto` and `firmware/common`,
which states the same `esp-hal` requirement.

`embassy-executor`, `embassy-futures`, `embassy-sync`, `embassy-time`, and `embedded-io-async` are
held the same way, through `esp-rtos` and `esp-hal`. So is `sdio`, which the P4 names for its
microSD card: esp-hal's SDMMC slot implements its bus trait, so a higher one is a second copy the
slot does not plug into. `block-device-driver` and `aligned`, which the P4 names beside it, are
held at the versions `sdio` builds against.

Each chip's PAC resolves once: `esp-hal` 1.3.0 and `esp-radio` 1.0.0-rc.0 both build against
`esp32c5` 0.5 and `esp32c6` 0.26, and the P4's `esp-hal` against `esp32p4` 0.5.

`trouble-host` 0.8.0 is the newest release, and is outside the family: nothing in `esp-radio`
depends on it. The release builds on `bt-hci` 0.10, and two of that version's bugs reached the
C6: its async encoder wrote a byte slice's length one too long, so the controller refused the
extended advertising data commands, and it declared no return for the replies to a central's
connection parameter request, so answering one panicked. `bt-hci` 0.11 fixes both, and no
`trouble-host` release builds on it yet.

So `Cargo.toml`'s `[patch.crates-io]` takes `trouble-host` from the
[`wowy/trouble`](https://github.com/wowy/trouble) fork, pinned by rev, from its branch
`trouble-host-0.8.0-bt-hci-0.11`: the published 0.8.0 with the one upstream commit that moves
TrouBLE to `bt-hci` 0.11, and nothing else of TrouBLE's `main`. The branch stays, since the rev is
fetchable only while a ref holds it.
Drop the patch entry when a `trouble-host` release builds on `bt-hci` 0.11 or later. Dependabot's
pull request for that release is the signal; until then it ignores `bt-hci`'s minor and major
releases, since one above what `trouble-host` builds on is a second copy whose types TrouBLE's API
does not take.

`esp-radio` builds on `bt-hci` 0.9, so `bt-hci` resolves twice, 0.9 and 0.11. Both are plain
types with no global symbols, and the controller plugs in through `bt-hci-transport` 0.1, which
both share. The C6 names `bt-hci` 0.11 itself, at the version the patched `trouble-host`
resolves, for the command that stops its advertising sets.

### Crates that double

The other half of the family is the dangerous half, because it resolves. `esp-alloc` is a
dependency of `esp-radio` *and* a direct dependency of the node. A version above what `esp-radio`
asks for is semver-incompatible with it, not in conflict with it. So Cargo adds a second copy
instead of refusing, and links both. The `esp-wifi-sys-*` bindings double the same way when anything
names them beside `esp-radio`:

- Two `esp-wifi-sys-*` each export `__esp_radio_printf` as `no_mangle`, and each carries its own
  copy of the IDF Wi-Fi blobs. `lto = "fat"` refuses the build. That is the cheap version.
- Two `esp-alloc` are two heaps. Only the direct copy takes `#[global_allocator]` and the `malloc`
  shims. Only that one is handed regions by `heap_allocator!` in `firmware/node/src/main.rs`. But `esp-rtos` and
  `esp-radio` allocate every task stack and every Wi-Fi driver queue through *their* copy's
  `esp_alloc::InternalMemory`. It reads its own `HEAP` static rather than going through those shims.
  So the firmware builds, links, and passes CI, then panics at `esp_rtos::start`, before the radio
  is up. The panic handler resets, so the board does it again: 88 boots in 20 seconds, never
  reaching `Ready`. No host build can see any of that.

A second copy does not need a manifest to arrive, either. `esp-sync` is a direct dependency of the
node alone, and `esp-metadata-generated` of none, yet either doubles in each firmware if anything
above it moves out of step.

### Holding the set

Every crate `esp-radio` also depends on is held at the version `esp-radio` resolves, and they all
move when it does. Two things hold that without a board to test on:

- `.github/dependabot.yml` ignores the incompatible bumps in each firmware directory;
- each firmware's CI job counts the versions before it builds.

By hand, from any firmware's directory:

```sh
cargo tree --locked -e normal --prefix none --format '{p}' \
  | awk '{print $1, $2}' | sort -u \
  | grep -E '^esp-(alloc|hal|metadata-generated|radio|rtos|sync|wifi-sys-esp32c[56]) '
```

They are direct dependencies for reasons that do not go away. `esp-alloc` is the node's and this
firmware's because each owns its heap and declares its regions. The P4's allocates nothing and has
no heap.

Updates on flash (`firmware/common/src/ota.rs`) go through `esp-hal`'s own flash driver, by way of
`esp-bootloader-esp-idf`'s partition regions. `firmware/c6-loader` calls the driver itself, since
no region covers all it writes (`firmware/c6-loader/src/flash.rs`). Dependabot ignores
`esp-bootloader-esp-idf`'s minor and major releases.

### Embassy and `embedded-io-async`

`embassy-executor`, `embassy-futures`, `embassy-sync`, `embassy-time`, and `embedded-io-async` are
held at the versions `esp-rtos` and `esp-hal` build against, and move with them. `embedded-io-async`
stays at 0.7, the newer of the two versions `esp-hal` 1.3 implements its async traits for. Three
cannot double quietly:

- the executor's `Spawner` would not type-check against `esp-rtos`'s;
- `embassy-time-driver` is `links`-keyed;
- a second `embedded-io-async` would have no implementation on the USB half.

None of the five is in the check, and Dependabot ignores their minor and major releases.

`embassy-sync` resolves twice in every firmware, 0.8 and 0.9, and that is known. `esp-hal` 1.3
builds against 0.9, and implements 0.8's `RawMutex` too, under an alias; `esp-sync` 0.4 and
`embassy-embedded-hal` 0.6 build against 0.8, and `esp-radio` against 0.9. Both are plain types
with no global state. The P4 and `firmware/common` name 0.9, for the GPS reader's channels and the
P4's signals. This firmware names 0.8, the version `trouble-host` builds against: its
`#[gatt_server]` takes a 0.8 `RawMutex`, and the signals here use the same copy. It moves to 0.9
when a `trouble-host` release does.

`embassy-futures` is held at 0.1 because `esp-hal` 1.3.0 depends on `embassy-futures` 0.1 directly,
so a higher minor is a second copy. Nothing suggests one would break the build or the board. It
is held so the tree adds no copy.

`esp-generate` is a version behind this set. Its scaffolding (`build.rs`, `.cargo/config.toml`) is
what was taken from it, not its dependency list.
