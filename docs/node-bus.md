# The node bus

The node bus is SPI between the device's P4 and its nodes, and the nodes' only link. The P4 is the
controller on two buses, A and B, and each node has its own CS line, called a slot: `A1` to `A7`
and `B1` to `B7`. The nodes sit on the wartui-carrier, which takes three, five or seven per bus
and names its sockets by the silk, `N1` to `Nn` ([On the carrier board](#on-the-carrier-board)).
A P4 without a carrier drives no node.

## Pins

The carrier wires them to the ESP32-P4-WIFI6:

| Signal | Bus A (SPI2) | Bus B (SPI3) |
| --- | --- | --- |
| SCLK, P4 → node | 20 | 31 |
| MOSI, P4 → node | 21 | 30 |
| MISO, node → P4 | 22 | 29 |
| IRQ, node → P4, one per bus | 23 | 28 |

| CS, P4 → node | Slot 1 | Slot 2 | Slot 3 | Slot 4 | Slot 5 | Slot 6 | Slot 7, 14-node carrier |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Bus A | 26 | 27 | 32 | 33 | 46 | 47 | 25 |
| Bus B | 50 | 49 | 5 | 4 | 3 | 2 | 24 |

On the XIAO ESP32-C5:

| Signal | Pin |
| --- | --- |
| SCLK | D8 (GPIO8) |
| MOSI | D10 (GPIO10) |
| MISO | D9 (GPIO9) |
| CS | D7 (GPIO12) |
| IRQ | D0 (GPIO1) |

## Pin behavior

- **SPI mode 0**, at 8 MHz, measured on the carrier. A carrier-10's soaks counted no errors at the
  P4 up to 26.67 MHz, and did at 40 MHz
  ([the sweep](node-bus-findings.md#clock-sweep-on-the-carrier-10-2026-11-08)). A carrier-14's did
  the same for all fourteen nodes, at both ends
  ([its sweep](node-bus-findings.md#the-weak-node-replaced-2026-11-30)), once one node was
  replaced. That node counted errors from 20 MHz, and failed at 26.67 MHz in both slots it was
  tried in ([the first sweep](node-bus-findings.md#clock-sweep-on-the-carrier-14-2026-11-30)).
- **The P4 drives SCLK and MOSI at 5 mA**, its weakest setting, to slow their edges. A carrier-14
  ([its sweep](node-bus-findings.md#weaker-sclk-and-mosi-drive-on-the-carrier-14-2026-12-27)) and a
  carrier-10 ([its soaks](node-bus-findings.md#the-weaker-drive-on-a-carrier-10-2026-12-27)) soaked
  clean at that drive at 8, 10 and 20 MHz.
  The P4 reads the drive back at boot, and reports an error if a pin differs.
- **No bus pin is a strapping pin** on either chip. The P4's are GPIO34–38 (ESP32-P4 datasheet
  v0.7). The C5's are GPIO2, 3, 7 and 25–28 (ESP32-C5 datasheet v1.5), which is why the node
  leaves D2 and D3 (GPIO25 and 7) unused. esp-hal's generated docs also flag the P4's GPIO32 and
  33, which the datasheet does not.
- **CS is active low and idles high.** The P4 drives each slot its board wires as a plain output,
  high from boot, and leaves the rest unconfigured. The node pulls its CS up, so it reads idle with
  no P4 attached.
- **MISO is pulled up on the P4**, so an empty slot reads constant bytes and fails the magic.
- **IRQ is one line per bus, shared and active low.** A node drives D0 push-pull, high to ask for
  a transfer. On the carrier, each node's D0 drives its own driver, which pulls the bus's shared
  line low, so no two D0 pins are ever wired together. The P4 pulls the line up.

Every transfer is a fixed 1,044 bytes each way. The framing, the acknowledgment, and the handshake
that re-arms the node between transfers, are in the `//!` of
[`crates/wartui-proto/src/bus/mod.rs`](../crates/wartui-proto/src/bus/mod.rs).

## Messages

A transfer carries records, each a type byte, a length and a body. The type byte is the message,
numbered per direction. The layouts are in the `//!` of each message in
[`crates/wartui-proto/src/bus/`](../crates/wartui-proto/src/bus/).

The P4 forwards every record a node sends to the host as `FromNode`, and every `ToNode` record the
host sends to the node. Beyond that it reads and writes only what its fleet planner and its node
image cache need:

| The P4 | Messages | Where |
| --- | --- | --- |
| Reads | `Heartbeat`, which it also forwards | [`firmware/p4-bridge/src/fleet.rs`](../firmware/p4-bridge/src/fleet.rs) |
| Writes | `Assign` and `Stop`: the planner decides what every node scans | [`crates/wartui-proto/src/fleet.rs`](../crates/wartui-proto/src/fleet.rs) |
| Writes, and reads the answer | `Recalibrate` and `Recalibrated`: each node calibrates its receiver after every boot, one at a time | [`crates/wartui-proto/src/calibrate.rs`](../crates/wartui-proto/src/calibrate.rs) |
| Writes | `UpdateChunk`, built from the node image it caches for `wartui update-nodes` | [`firmware/p4-bridge/src/cache.rs`](../firmware/p4-bridge/src/cache.rs) |

The host sends only the update conversation's records and `Recalibrate`. A change to `Heartbeat`,
`Assign`, `Stop`, `Recalibrate` or `Recalibrated` costs a P4 reflash as well as a node update;
`UpdateChunk`'s layout is in the frozen core.

| Up, node → P4 | Message | Body bytes | Down, P4 → node | Message | Body bytes |
| --- | --- | --- | --- | --- | --- |
| 1 | `Heartbeat` | 63 | 1 | `Assign` | 8 |
| 2 | `Sightings` | up to 1,024 | 2 | `Stop` | 0 |
| 3 | `UpdateStatus` | 6 | 3 | `UpdateBegin` | 41 |
| 4 | `Panic` | 6 to 246 | 4 | `UpdateChunk` | 6 to 1,029 |
| 5 | `Listen` | 19 to 499 | 5 | `UpdateCommit` | 1 |
| 6 | `Recalibrated` | 9 | 6 | `UpdateAbort` | 1 |
| | | | 7 | `UpdateConfirm` | 0 |
| | | | 8 | `Recalibrate` | 0 |

`Listen` goes behind each heartbeat while the node has dwelt since the last one it tried: what
its radio received on each channel, for the host's per-channel receive floor. The node's MAC, a
count, then a 12-byte record per channel in scan-table order: the channel, the dwells it covers,
frames of any type, beacons and probe responses, the weakest frame's RSSI, and the lowest and
highest noise floor. The three readings are 0 on a channel that received no frame. The counts
saturate. It is best-effort, as a sighting batch is: a failed delivery's record can still reach the
host when the P4 next clocks, so the node drops the counts either way rather than count a dwell
twice, and waits 30 s before the next try. Its layout is in
[`bus/listen.rs`](../crates/wartui-proto/src/bus/listen.rs).

`Recalibrate` asks a node to calibrate its receiver again. The P4 asks once after every boot of a
node, and a run once more for a node it finds deaf on a channel. The node does it between dwells or
Bluetooth scans, and answers `Recalibrated`: its MAC, a result byte and the milliseconds it took.

| Result | Means |
| --- | --- |
| 1 | The receiver calibrated. |
| 2 | The PHY library did not calibrate it. |
| 3 | The radio is off. |
| 4 | An update was running. |

The time is 0 unless a calibration was attempted. A node never calibrates again by itself:
calibrations at the same moment spoil each other, and only the P4 can keep them apart. The layout is
in [`bus/recalibrate.rs`](../crates/wartui-proto/src/bus/recalibrate.rs).

The P4 keeps the calibrations apart, with or without a host:

- **It waits until 3 s after the last node booted.** Boots less than 3 s apart hold it back for at
  most 10 s from the first of them, so a node that keeps restarting does not stop the rest.
- **It asks one node at a time**, and leaves 500 ms after each answer, the host's requests included.
- **A node that does not calibrate is asked again** 2 s later, five times in all. One being updated
  is asked until its update ends.
- **It asks only a node of this build's major and minor with its radio on.** A node off the bus is
  asked when it returns.

A heartbeat is never resent. Every other record waits for the peer to acknowledge the transfer that
carried it, and is resent until it is, up to three tries. A node sends one transfer of records at a
time. The P4 sends a node up to two, numbered in the header's flags, and the node takes them
strictly in order, so a record never reaches a node ahead of one sent before it. A node that has
taken none since boot takes only one flagged `SYNC`, which the P4 sends whenever a node's header
acknowledges nothing.

## On the carrier board

The carrier comes with 6, 10 or 14 node sockets: 3, 5 or 7 per bus, from slot 1. Its I/O expander
sits at 0x20 on I2C0 (SDA GPIO7, SCL GPIO8, 400 kHz), which it shares with the GPS receiver at 0x42.
Driving a port high powers its node:

| Bus A slot | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Port | P17 | P16 | P15 | P14 | P13 | P12 | P11 |

| Bus B slot | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Port | P00 | P01 | P02 | P03 | P04 | P05 | P06 |

- **The P4 reads the carrier from the expander at boot.** Each node enable is pulled down on the
  board, so with every port an input, a wired socket's port reads low and a spare one high. No
  answer at 0x20 is no carrier: the P4 reports an error and drives no slot.
- **A cold boot powers every node, one after another.** The P4 makes every port an input, which turns
  every node off, writes the outputs low, makes only the node ports outputs, then raises them in slot
  order, one a write and 100 ms apart. At power-up every port is an input, so every node starts off.
- **The ports never rise together**, because several nodes that start in the same instant brown out
  and reset, on a steady supply too ([the bench](deaf-calibration-findings.md)).
- **A P4 reset leaves running nodes running.** The expander keeps its registers through one, and the
  P4 finds its own node ports set as outputs. It powers only the nodes whose output is low, one
  after another too.
- **Inputs that match no carrier are a broken board.** The P4 reports an error, powers nothing, and
  drives no slot.
- **A power-cycle holds one node off for 1 s**, then powers it again. The host asks for it with `p`
  in the fleet view or `wartui power-cycle`. A node with its own USB plugged in stays powered.
- **Nodes that start 100 ms apart can still come up deaf on some channels**, because their first
  calibrations spoil each other. So the P4 has each calibrate again, one at a time
  ([Messages](#messages)).
- **The P4 restarts every node** in three cases. It writes every node port low and
  holds them for 2 s, so that a running node loses power and its slot reads as absent. Then it raises
  them 100 ms apart, as at a cold boot, so every node starts from a clean power-on:
  - **Two or more present nodes dropping at once, and none left, read as a lost node supply**,
    unless the host was power-cycling them. The P4 cannot sense the carrier's node supply and stays
    up on its own USB-C, with every node port high.
    The reboot that ends an update can drop every node too. So during an update, and until 65 s
    after its last record, the P4 leaves the ports alone and gives any node 5 s to come back. When
    none does, the supply is out.
  - **Two nodes that restart from lost power within 10 s read as a dip in the node supply.** A dip
    too short for the bus to count every node absent shows only in heartbeats: a counter lower than
    the last, and a reset cause of `power_on` or `brownout`. A restart of the P4's own making, a
    power-cycle included, does not count. The P4 answers at most one dip a minute, so a weak
    supply cannot keep the fleet down. It answers one that comes sooner once the minute is over,
    unless every node restarts for another reason first. A dip during a node's update
    waits too, until 65 s after the last update record the P4 queued, so that no node loses power
    as it writes its flash or first boots the new image.
  - **The host asks**, as `wartui update-nodes` does once the nodes have rebooted into a new image.
- **A restart the expander does not take stays owed.** When the P4 cannot write the node ports low,
  it tries again every 2 s until it can, and leaves the ports as they are meanwhile. It logs and
  counts the reason once, and a host that asked is answered `Failed` at the first try. Power-cycles
  are served between tries, and a new loss, dip or request is tried at once.
- **Raising each port is tried until the expander takes it**, before the next, since a failed write
  leaves its node and those after it off. A host waiting for a restart or a power-cycle is answered
  `Failed` meanwhile, once.
- **No node present 5 s after a power-up reads as a lost node supply too.** The P4 logs and counts
  it once and leaves every port high. The nodes start together when the supply returns, so some may
  brown out once and start again, and the first to appear marks it back. This needs the P4 powered
  over DATA meanwhile: when both supplies go, the P4 boots and powers the nodes in turn. With no
  node seated the P4 waits, and a node seated later has power at once.
- **A power-cycle or restart request is served at once, also during that wait**, which then goes on.
- **A node powered over its own USB keeps the P4 from seeing a lost node supply**, since it stays
  present. The other nodes start together when the supply returns, which reads as a dip. Unplug it,
  or power the carrier first.
- **`Status` reports the node supply** as the P4 takes it to be: the losses since boot, dips
  included, when the last began, when a node last answered after one, and whether it is out now
  (`link::SupplyStats`). The supply is back once a node answers.
- **IRQ is active low**, as [Pin behavior](#pin-behavior) says, and the carrier pulls it up.
- **GPIO25 and GPIO24 are the 14-node carrier's slot 7 CS lines.** They are the P4's
  USB-Serial-JTAG pads, so only the 14 takes them from it. The carrier's CS pull-ups hold both high
  until the P4 drives them.
- **The lid fan header takes a 4-pin PWM fan**, a Noctua NF-A6x15 5V PWM, on every carrier.
  GPIO51 is its PWM output at 25 kHz, inverted: GPIO51 high holds the fan's PWM input low, so the
  duty is the share of each period GPIO51 is low. While GPIO51 is undriven, as with the P4 in reset,
  the fan runs at full speed. GPIO52 is its tach input, two falling edges a revolution, pulled up
  on the board. The P4 keeps the duty in its settings sector, the first sector of its `nvs`
  partition, as a record tagged `F`, and boots into it; the host sets it with `wartui fan` or
  settings (`crates/wartui/README.md` § "The lid fan"). With no carrier, the P4 configures neither
  pin. The same sector holds the channel pool, tagged `P`, and the planner and its sparse node
  count, tagged `D` and `S`, on every P4, carrier or not (`crates/wartui-proto/src/settings.rs`).
- **The silk names the sockets `N1` to `Nn`**, bus A first: `N1` to `Nk` is bus A, with *k* per
  bus, and bus B follows. So `B1` is `N4` on the 6, `N6` on the 10 and `N8` on the 14. The fleet
  view, `sniff`, `status` and `--slot` use the silk names. A capture stores the bus name, beside the
  carrier in `capture.node_board`.

## What never changes

Part of the bus is frozen, so firmware that keeps to it can always be updated over the bus by any
later wartui. The frozen core is the transfer and its handshake, records, the heartbeat's first 11
bytes, the update records, the `trial` sector, the partition table and what a P4 owes a node.
The list is in the `//!` of
[`crates/wartui-proto/src/bus/mod.rs`](../crates/wartui-proto/src/bus/mod.rs).

## Wiring two nodes without a carrier

One XIAO ESP32-C5 per bus, on slots `A1` and `B1`:

| XIAO ESP32-C5 | P4, bus A | P4, bus B |
| --- | --- | --- |
| D8 | 20 | 31 |
| D10 | 21 | 30 |
| D9 | 22 | 29 |
| D7 | 26 | 50 |
| D0 | 23 | 28 |
| GND | GND | GND |

- Power each board from its own USB.
- Wire GND between the boards, and nothing between their 5V or 3V3 pins.
- Keep the jumpers short.

The P4 logs `A1 appeared` when the first good transfer arrives, then one line of counters per
slot every 5 s. On a carrier the line names the socket, `N1 appeared`. Run
`wartui --log-file wartui.log run` to see them. Each node prints its own counters on its USB port
every 10 s.
