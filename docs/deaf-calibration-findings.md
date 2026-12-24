# Deaf calibration findings

Bench record for [#843](https://github.com/wowy/wartui/issues/843) and
[#885](https://github.com/wowy/wartui/issues/885), 2026-12-24: is a node that is
[deaf on a channel](../crates/wartui/README.md#a-node-deaf-on-a-channel) badly calibrated, and does
calibrating it again cure it?

**Yes to both. A deaf node holds a wrong receive DC-offset table from boot. Calibrating again, with
no reboot, brought back 61 of 64 deaf nodes. Restarting Wi-Fi alone, or doing nothing, brought back
none of 76.**

**Node 0.8.7 does this once, 10 s after its own boot, without the step that starts a transmit
tone.** [That bench](#calibrating-once-after-every-boot) is the second half of this record.

## The bench

- One 14-node device (`9D:6C`) in one room on one day, with throwaway builds of P4 3.1.3 and node
  0.8.6, `esp-phy` 0.4.0 and `esp-wifi-sys-esp32c5` 0.4.0. None of them is in the tree.
- **Together:** the P4 switched every node off for 5 s, then on 100 ms apart. **Alone:** one
  `power-cycle` at a time. `update-nodes --force` does not make deaf nodes on its own, because the
  device restarts the nodes in turn after it (#657).
- Every node swept the same 12 channels, so each start gave a map of the whole node. The Bluetooth
  controller stayed off, since it holds the PHY up while Wi-Fi restarts.
- A round was a start, a 75 s capture with `--keep-deaf`, a treatment, and another 75 s. The nodes
  were treated a second apart, so none calibrated beside another.
- Each node sent its calibration to the capture as `Panic` records.
- A pair is one node on one channel. It is deaf by #652's rule: its weakest frame 6 dB or more above
  its median when started alone, no frame at all, or under 30% of its beacons. A node is deaf with 5
  or more of its 9 to 12 countable pairs deaf, and healthy with 2 or fewer.

**These rates are not the shipped ones.** 100 ms apart is a bench setting that makes deaf nodes on
demand. The shipped P4 powers the nodes 500 ms apart, where #649 measured 3 of 76 pairs deaf (4%).

The bench node build is not the cause. Stock 0.8.6 nodes under the same bench P4 had 12 and 13 of 25
pairs deaf after two starts together, and 1 and 3 after two alone.

## Starting together makes whole nodes deaf

| Start | Pairs deaf | Nodes deaf |
| --- | --- | --- |
| Alone | 33 of 608 (5%) | 0 of 56 |
| Together | 1,020 of 1,976 (52%) | 140 of 182 |

A drive shows a deaf pair because each node holds a few channels. Swept across 12, a deaf node is
deaf on most of them.

## Calibrating again cures it

| Treatment | Time | Deaf nodes | Back to healthy | Still deaf |
| --- | --- | --- | --- | --- |
| Wi-Fi restarted with a full calibration | 567 to 613 ms | 46 | 44 | 0 |
| Wi-Fi restarted alone | 6 to 7 ms | 40 | 0 | 36 |
| The tracking's calibration, Wi-Fi left running | 44 to 58 ms | 18 | 17 | 0 |
| The tracking called with nothing to do | under 1 ms | 36 | 0 | 33 |

The nodes in neither column had 3 or 4 deaf pairs. No healthy node went deaf after any treatment.

The first two arms were drawn at random, and every node had both. The random draw failed in the
first three tracking rounds, giving some nodes the control every time. The last two fixed the arms
by slot to cross them over. One node, B3, never had the tracking's calibration.

## What is wrong is the receive DC-offset table

The PHY library keeps its state in `phy_param`. From `0x138` it holds the receiver's DC offsets as
I/Q pairs around a mid-scale of 256, nine gain steps to a block: two blocks for 2.4 GHz, then the
5 GHz sub-bands from `0x180`.

- **The top gain step is off.** In every one of the first 68 deaf states, the entry at `0x1a0`, the
  highest gain of the first 5 GHz block, was outside that node's healthy range. In the 93 healthy
  ones it never was. The rule was then fixed and tried on four new rounds: it flagged 56 of 57 deaf
  states and 2 of 41 healthy ones.
- **Some calibrations never converged.** In 43 of the 68, all 36 entries of the 2.4 GHz blocks were
  exactly 256. No healthy state had more than 21. It is no rule by itself, since other deaf states
  had none.
- **Each band's deafness follows its own block.** This is how well a block's distance from healthy
  separates deaf from healthy pairs, where 0.5 is chance and 1 is perfect:

  | Channel | Its best block | Separation |
  | --- | --- | --- |
  | 1, 6, 11 | `0x138` | 0.92, 0.91, 0.97 |
  | 36, 40, 44 | `0x180` | 0.95, 1.00, 0.98 |
  | 149 | `0x210` | 0.94 |
  | 157 | `0x234` | 0.98 |

- **The cure puts it back.** The `0x1a0` entry ended a median of 1 count from healthy after a full
  calibration and 0.5 after the tracking's, against 25 after the controls.
- **The 2.4 GHz I/Q calibration is not needed for the cure.** The tracking does not redo it, and it
  still cured 12 of 12 deaf pairs there, against 6 of 28 in its control. The same pass also redoes
  the ADC's DC calibration, writes the gain table and retunes the channel, so the bench does not
  show that new DC offsets alone would do.

A wrong offset matters most at the highest gain, which weak frames need. That fits a node that still
decodes strong frames and reports a normal noise floor.

## Tracking the PHY as ESP-IDF does would rarely help

`phy_param_track_tot` calibrates again only once the die is 30 units from its last calibration. The
units move roughly as the die temperature does in °C.

The nodes started together, half of them called it once a second, and the fan was off for 23
minutes. They warmed by 16 to 28 °C and leveled off at 53 to 64 °C.

- **One of the seven tracking nodes reached the gate.** Its table was redone in 46 ms, and it went
  from 5 to 7 deaf channels to 1.
- **The other six stayed as they were**, as did the seven that never called it.
- The one node that started fully healthy stayed so while it warmed by 17 °C on its boot
  calibration.

## Calibrating again takes a patch

- **`esp-phy` has no way to ask.** Its `calibrated` flag is private.
- **The library ignores a second full calibration.** `register_chipv7_phy` skips the receive steps
  while its own flag, `phy_param[0x23]`, is set. A call that leaves it set returns success and
  calibrates nothing.
- **The tracking's calibration is the smaller change.** Moving the stored temperature at
  `phy_param[0x400]` 60 units from the current one opens the gate for the next call. It needs the
  receiver idle, so it goes between dwells.

`firmware/node/src/calibrate.rs` does the last of these from the node itself, with no patch.

These offsets were read by disassembly and hold for `esp-wifi-sys-esp32c5` 0.4.0 only.

After every treatment the MAC still matched no address (`silence::holds`), so the node acknowledges
no frame. That says nothing of the calibration itself: its I/Q step starts a transmit tone
(`phy_start_tx_tone_step`), as the one at boot does.

## Calibrating once after every boot

The second bench, for #885, ran on the same device the same day. The nodes swept the same 12
channels and started 100 ms apart unless a row says otherwise. Each start was judged before and
after the treatment, as above.

### The transmit tone is not needed

The tracking's calibration starts its tone in one step, `phy_set_rx_gain_cal_iq`. A linker wrapper
can skip it. In 12 starts, every node had each treatment four times, by schedule:

| Treatment | Deaf nodes | Back to healthy | Still deaf |
| --- | --- | --- | --- |
| Without the I/Q step | 37 | 37 | 0 |
| With it | 37 | 36 | 0 |
| None | 40 | 0 | 38 |

Without the step it took 32 to 45 ms, and with it 44 to 61 ms. By disassembly, nothing else the call
reaches starts a tone.

### Nodes must not calibrate at the same moment

| Treatment | Nodes calibrate | Deaf nodes | Back to healthy | Still deaf |
| --- | --- | --- | --- | --- |
| Without the I/Q step | 500 ms apart | 109 | 101 | 1 |
| With it | 500 ms apart | 58 | 55 | 0 |
| Without it | within 28 ms | 37 | 19 | 10 |
| With it | within 25 ms | 43 | 16 | 13 |

The first two rows hold every spaced run, the 12 starts above included. No healthy node of 23 went
deaf in them. The one node still deaf had a new table that was wrong too. When all calibrated at
once, healthy nodes also lost channels: of 13, 4 stayed healthy, though none went deaf.

So a node calibrates a fixed time after its own boot. The P4 powers the nodes 500 ms apart, which
keeps their calibrations that far apart.

### Bluetooth is not disturbed

With the Bluetooth controller up on every node, the calibration cured 45 of 51 deaf nodes and left 1
deaf. These are in the table above. The node scanning Bluetooth heard 92 to 100 advertisers before
it and 92 to 98 after.

### Node 0.8.7

These runs had the shipped code, with one bench addition: every node swept the 12 channels. Each
start was captured once, after the calibration was due. All 224 calibrations ran, 10.0 s after boot,
in 33 to 47 ms, and `silence::holds` was true after each.

A pair is judged against the same pair on nodes started alone. That reference drifts: nodes started
alone in the evening scored 11.7% deaf against the morning's. So both are given:

| Nodes | Started | Deaf nodes, morning reference | Evening | Deaf pairs, morning | Evening |
| --- | --- | --- | --- | --- | --- |
| 0.8.7 | 100 ms apart | 3 of 112 | 0 of 112 | 10.9% | 9.5% |
| 0.8.7 | 500 ms apart | 0 of 112 | 0 of 112 | 11.6% | 11.9% |
| Not calibrated again | 500 ms apart | 0 of 56 | 0 of 56 | 11.7% | 9.5% |
| Not calibrated again | alone | 1 of 56 | 1 of 56 | 11.7% | 7.8% |

The last evening figures judge each round against the other three.

- **At 100 ms it cures nearly every node.** Without it, 114 of 168 were deaf the same way.
- **At the shipped 500 ms it shows no gain here.** No node was deaf there without it either, and the
  pairs differ by no more than the reference drifts. What it is for is the start that goes wrong
  anyway.

**A Bluetooth scan is held back for it.** Those starts calibrated before any scan began. With a run
already scanning when the 10 s came, the P4 gave Bluetooth to B1, in the middle of the start order,
and a build that scanned on calibrated it 127 and 351 ms late. A scan lasts 500 ms, as long as the
gap to the next node. 0.8.7 starts no scan in the last second, and was 1 to 2 ms late in three
starts. Sweeping nodes were late by up to a dwell, 125 ms.

As shipped, on P4 3.1.3, all 14 nodes took 0.8.7 over the bus and confirmed it. In the
[bench check](../firmware/node/README.md#bench-check), the node holding Bluetooth reported
advertisers, the other 13 reported networks on both bands, and no node turned its radio off.

## Not measured

- Whether the transmit tone of the calibration at boot reaches the antenna, or the one without the
  I/Q step puts anything there.
- An update running as the calibration comes due. The node then skips it, so that a cancelled update
  does not have every node calibrate at once.
- Any other device or room, a drive, or a cold car.
- A rule that finds a bad table without knowing the node's healthy one.
- Why nodes that calibrate at the same moment disturb each other: by radio, or through their shared
  supply. They do it without the transmit tone too.
- Channel 56 tells nothing here. One strong transmitter nearby drowns it.
