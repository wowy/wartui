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

**Three drives on 0.8.7 showed no gain** over [one earlier drive](#three-drives-on-node-087): 2 of
36 pairs read deaf on each. Of four power-cycles, three left the node deaf again, one of them
marginally, and the fourth was not judged.

**A calibration during a drive cured nothing either**, on [node 0.9.0](#two-drives-on-node-090). On
`9D:6C`, 64 has read deaf on seven drives in a row, with four boards. So that fault is not a board's.

**Ten nodes can start in the same instant** if the P4 then has them calibrate one at a time: none of
240 was deaf, on [two 10-node devices](#every-node-at-once-on-two-10-node-devices).

**Fourteen should not.** Three to five of them [browned out](#a-14-node-device-browns-out-at-once) as
they started, every time, and came up on a second try. Powered 100 ms apart, none did.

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
deaf on most of them. The [drives on 0.8.7](#three-drives-on-node-087) had another kind: nodes deaf
on one or two channels and healthy on the rest they held.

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

## Three drives on node 0.8.7

For [#888](https://github.com/wowy/wartui/issues/888), 2026-12-25: three drives of 24, 34 and 67
minutes on the same device (`9D:6C`), P4 3.1.3, every node on 0.8.7. A phone ran the captures and
fed its own Wi-Fi sightings in beside the nodes'. The first two scanned Wi-Fi alone. In the third,
N14 scanned Bluetooth, so the nodes held other channels.

**The count of deaf pairs did not change.** Each drive had 2 of 36, as the 12-17 drive did on 0.8.3.
That is one earlier drive, so it shows no gain rather than proving there is none.

Two rules are used below:

- **The count here** takes a pair's weakest frame over a whole power-on of 1,000 dwells or more. The
  pair is deaf if that is -85 dBm or stronger (-91 on 2.4 GHz) in any power-on of the drive.
- **The run's verdict** is the first one, at 1,000 or 2,000 dwells, and it stands. A pair judged
  deaf can still hear a weaker frame later.

| Drive | Pairs that read deaf |
| --- | --- |
| 12-17, node 0.8.3 | N10 (`4C:24`) on 48, N12 (`58:18`) on 64 |
| 12-25, 24 min | the same two |
| 12-25, 34 min | the same two |
| 12-25, 67 min | N11 (`FD:10`) on 52 and 64 |

Each deaf node heard its other channels normally, down to -90 to -97 dBm. The bench above cured
whole nodes, deaf on 5 or more channels. Its pairs still read 8 to 12% deaf with or without the
calibration, so a single deaf pair is not what it showed a cure for.

### Most of the pairs are really deaf

The phone gives a second opinion: of the networks it heard at -85 dBm or below on a channel, how
many did the node on that channel hear? Nodes read about 10 dB stronger than the phone here, so a
healthy node should hear nearly all of them.

| Pair | Heard | A healthy pair to compare | Heard |
| --- | --- | --- | --- |
| N12 on 64, 34 min | 4 of 12 | N12 on 52, same drive | 37 of 39 |
| N11 on 64, 67 min | 9 of 17 | N12 on 56 and N13 on 60, same drive | 17 of 17 |
| N11 on 52, 67 min | 25 of 33 | N12 on 52, the other two drives | 51 of 53 |
| N10 on 48, 24 and 34 min | 93 of 106 | N1 on 48, 67 min | 158 of 179 |

- **64 and 52 are clear.** Chance gives a gap that wide less than 1 time in 100.
- **N12 on 64 in the 24-minute drive is undecided.** The phone heard only 5 networks there, none at
  -85 dBm or below, and the node heard all 5. Nearly all its 4,014 frames came in the first 6
  minutes, from 6 networks, with the device parked or barely moving.
- **N10 on 48 is milder.** The phone cannot tell it from N1 there. But only 2 to 5% of its networks
  were at -82 dBm or below, against 23% for N1. It heard 1.4 to 1.6 networks for each one the phone
  did, where its neighbors on 36, 40 and 44 heard 2.1 to 3.3. N1 heard 1.7, against 1.5 to 2.3.
- **N10 also reads about 5 dB too strong on 48**, for strong networks as well as weak: 16 dB over
  the phone, against 9 to 13 for the healthy nodes on 36 to 48, and 10 for itself on 153. So its
  weakest frame of -83 overstates how deaf it is.
- **The channels are not at fault everywhere.** On another device, healthy nodes reached -93 to -96
  dBm on 48, 52 and 64 (12-18).

### Counting only while moving did not cause them

Replayed over the `listen` rows, the rule that counts dwells only while the device moves gives all
nine stored verdicts, to the record. The rule before it, on every dwell, gives those nine and three
more, all in the 24-minute drive, 20% of whose records arrived while it was not moving:

- N10 on 9 and N7 on 5, both at -91 dBm. Both were healthy: they later heard down to -96 and -100.
- N12 on 64, which is undecided, as above. It had too few frames while moving to be judged.

### No power-cycle showed a cure

| Cycled | Deaf on | After it |
| --- | --- | --- |
| N10, 24 min | 48 | deaf again |
| N10, 34 min | 48 | deaf again at -84 dBm, marginally: it reached -86 21 minutes later |
| N12, 34 min | 64 | not judged in the 12 minutes left; weakest still -82 dBm |
| N11, 67 min | 52, 64 | deaf again on both |

Each cost the node its share for up to 9 s, and 11 or 12 nodes were dealt new shares twice within 3
s. The fleet's sighting rate moves more than that from one minute to the next.

### What these drives left open

- **Board, slot or channel.** `4C:24` was deaf on 48 in every capture where it held 48, back to
  12-03, but always as the same slot where a slot was recorded. `58:18` heard 64 well on 12-03, so
  that one is not a lasting fault of the board. No node on this device has heard 64 well since.
- **Whether each boot's calibration ran.** The node logs it to its own console, and nothing in a
  capture shows it.
- **Fewer than 500 ms between nodes.** These drives all used 500.

## Two drives on node 0.9.0

2026-12-26, the same device, P4 3.1.4, every node on 0.9.0, over Bluetooth from a phone that fed its
own Wi-Fi sightings in. The host asks a node it finds deaf to calibrate again, once a run. N14
scanned Bluetooth, and N12 did after the restart below. The host also judged each channel in
windows, so a node could be judged again.

| Drive | Judged deaf | The calibration |
| --- | --- | --- |
| 27 min | N11 (`4C:24`) on 52 at 22.2 min | ran, in 35 ms |
| 59 min | N11 on 64 at 13.8 min | ran, in 35 ms |

### The calibration changed nothing

The 59-minute drive, N11's five channels. "After" ends when the device lost power, at 39 minutes:

| Channel | Dwells before | Weakest before | Dwells after | Weakest after |
| --- | --- | --- | --- | --- |
| 52 | 1,273 | -79 dBm | 2,360 | -77 dBm |
| 64 | 1,273 | -76 dBm | 2,359 | -76 dBm |
| 116 | 1,272 | -94 dBm | 2,360 | -95 dBm |
| 128 | 1,272 | -95 dBm | 2,360 | -95 dBm |
| 140 | 1,272 | -94 dBm | 2,360 | -96 dBm |

- **It was judged deaf again** on 52 and 64 at 25.5 minutes.
- **The phone agrees on 52.** Of the networks the phone heard there at -80 dBm or below, N11 heard
  23 of 39 before and 18 of 45 after. On 116, 128 and 140 together it heard 36 of 37 after. On 64
  the phone heard only 6 after, too few to say.
- **Nor did a restart cure it.** The device was without power for about 4 minutes, parked, and every
  node calibrated at its boot. N11 was deaf on 52 and 64 again.
- **The 27-minute drive cannot say.** N11 had 428 dwells a channel after its calibration, too few
  for a verdict.

### The fault does not follow the board

Every drive of `9D:6C` with `listen` rows since 12-17, the weakest frame in any power-on of 1,000
dwells or more. A slash parts two power-ons:

| Drive | Slot | Board | 52 | 64 |
| --- | --- | --- | --- | --- |
| 12-17 | N12 | `58:18` | -90 | **-84** |
| 12-25, 24 min | N12 | `58:18` | -92 | **-83** |
| 12-25, 34 min | N12 | `58:18` | -91 / -90 | **-82 / -82** |
| 12-25, 67 min | N11 | `FD:10` | **-81 / -84** | **-83 / -79** |
| 12-26, morning | N12 | `7B:14` | **-80 / -79** | **-79 / -82** |
| 12-26, 27 min | N11 | `4C:24` | **-76** | **-76** |
| 12-26, 59 min | N11 | `4C:24` | **-79 / -75** | **-76 / -76** |

- **64 is deaf with all four boards, and 52 with three of them.** The same slots hear 116, 128 and
  140 down to -93 to -97 dBm.
- **The channels are not at fault everywhere.** On `D0:1C`, 52 and 64 reached -89 to -93 dBm on 12-15
  and 12-18.
- **Slot or channel is open.** Only N11 and N12 have held 52 and 64 on this device since 12-17. A
  drive with both taken out, so that other slots hold them, would tell.
- **48 looks different.** N10 was deaf on it with `4C:24`, and heard no weak frame there after the
  first minutes with `FD:10`. N1 heard it down to -94 and -95 dBm on both of these drives.

## Every node at once, on two 10-node devices

2026-12-27 and 28, for [#888](https://github.com/wowy/wartui/issues/888): can a device power every
node in the same instant, if the P4 then has them calibrate one at a time? A device that can needs
no power control per node to start.

**Yes, on `D0:1C` and `E6:A0`.** Of 540 node starts powered at once and not yet calibrated, 132 were
deaf. Once the P4 had calibrated them in turn, none was deaf on the bench, in any kind of start, and
none on a drive.

### The builds

Throwaway builds of P4 3.1.4 and 3.1.5 and node 0.9.0. None of them is in the tree.

- **The P4 raises every node port in one write.** It tries no node first, spaces nothing, and does
  not restart the nodes after a dip or an update.
- **It then sends `Recalibrate` to one node at a time**, the next at least 500 ms after the last
  answer. Ten nodes take 5 to 6 s. It does so again for any node that reboots.
- **The node's own calibration, 10 s after its boot, is off.** Nodes that boot together would run it
  together, which [spoils it](#nodes-must-not-calibrate-at-the-same-moment).
- **"Staggered" below is the shipped start**: 500 ms apart, with the node's own calibration.

Every node swept the same 12 channels. Pairs and nodes are judged as in [the bench](#the-bench)
above, against the same nodes started alone. The limits were set before the data: at most 2 of 120
nodes deaf, deaf pairs within 3 points of the staggered start, and frames a dwell, beacons a dwell
and networks within 10% of it.

### The bench

| Start | `D0:1C` deaf nodes | Deaf pairs | `E6:A0` deaf nodes | Deaf pairs |
| --- | --- | --- | --- | --- |
| At once, not calibrated | 80 of 360 | 25.6% | 52 of 180 | 32.9% |
| **At once, calibrated in turn** | **0 of 120** | **3.3%** | **0 of 120** | **1.5%** |
| At once, calibrated with the I/Q step | 0 of 120 | 4.1% | not run | |
| Staggered | 0 of 120 | 5.4% | 0 of 120 | 1.7% |

- **The I/Q step showed no gain**, so the rest of the bench left it out, as the shipped node does.
- **Reception matched.** On `E6:A0`, frames a dwell were 1.00 times the staggered start's, beacons
  0.99 times, and the median start heard 127 networks against 128.
- **Every node came up in every start**, with no brownout. The lowest rail was the same as the
  staggered start's on each device: 3.16 V on `D0:1C` and 3.20 V on `E6:A0`.

The other ways nodes start together, the P4 calibrating with no host asking:

| Start | `D0:1C` deaf nodes | Deaf pairs | `E6:A0` deaf nodes | Deaf pairs |
| --- | --- | --- | --- | --- |
| No scan running | 0 of 40 | 5.3% | 0 of 40 | 0.7% |
| A scan with Bluetooth running, 9 nodes judged | 0 of 36 | 7.9% | 0 of 36 | 1.1% |
| The same start, then Wi-Fi alone | 0 of 40 | 6.7% | 0 of 40 | 1.9% |
| `update-nodes`, which reboots all ten | 0 of 80 | 8.7%, 14.9% | 0 of 40 | 0.9% |
| Node supply cut, P4 left on | 0 of 40 | 4.9% | not run | |
| Cold start, both cables out | 0 of 100 | 8.3%, 4.6% | not run | |

### Three comparisons missed a limit

All were on `D0:1C`. Two were run again with the staggered start beside them, and neither miss came
back:

| Rounds | At once | Staggered | Apart |
| --- | --- | --- | --- |
| 4 updates, against that morning's starts | 8.7% | 5.4% | **3.3 points**, networks **18% fewer** |
| 4 more, a staggered start before each | 14.9% | 13.5% | 1.4 points |
| 4 cold starts, against warm staggered ones | 8.3% | 3.4% | **4.9 points** |
| 6 more, against 6 cold staggered ones | 4.6% | 8.4% | 3.8 points fewer |

The room drifted through the day: nodes started alone went from 4.0% to 7.8% by mid-morning. So the
first of each pair compared two different times or two kinds of start. The last row does not show
that starting at once is better.

The third is the scan with Bluetooth: 1.15 and 1.12 times the frames a dwell of that morning's
starts, where the limit was 10% either way. It was not run again there. On `E6:A0`, with a staggered
start beside it, it was 0.99 times.

### Weak on 36 and 48 however they start

The rule skips a pair that nodes started alone do not normally hear, so "0 deaf" says nothing about
these. Each heard under a quarter of its siblings' frames, started alone and staggered included:

- **`E6:A0`**, in every kind of start: N2 and N9 on 36, and N4, N8 and N9 on 48.
- **`D0:1C`**: N7 on 48 in every kind, and on 36 in most.

Neither start causes it. The bench heard only 2 to 4 networks on each of these channels, so a node's
place on the board may decide it. N7's antenna was found loose after the bench and tightened. On the
drive below N7 heard 36 down to -94 dBm, and it had reached -92 and -93 dBm on three earlier drives.

### One drive

2026-12-28, `D0:1C` on the bench build from a cold start, 33 minutes over Bluetooth to a phone. Ten
nodes stayed up, none restarted, and the host judged no pair deaf.

Two earlier drives of the same loop are the comparison. Each shares about 94% of its 100 m squares
with this one, and these are the networks the nodes heard on the shared part:

| Drive | Device | Firmware | Start | Networks | This drive there |
| --- | --- | --- | --- | --- | --- |
| 12-15 | `D0:1C` | P4 3.1.2, nodes 0.8.1 | staggered, no second calibration | 10,801 | 10,799 |
| 12-26 | `9D:6C`, 14 nodes | P4 3.1.3, nodes 0.8.7 | staggered, own calibration | 11,015 | 10,798 |

- **On the same device, nothing changed.** Each drive heard 89% of the networks either one did. Over
  the 36 pairs of a node and a channel it held on both, the median difference in the weakest frame
  was 0 dB.
- **On 5 GHz it was 5,273 networks against 5,508**, and on 2.4 GHz 5,529 against 5,296. One drive of
  each cannot say whether that is more than chance.
- **Neither is a comparison with the shipped build.** `D0:1C` has not driven this loop on node 0.9.0.
  Node 0.8.7 calibrates as 0.9.0 does, but on another device with four more nodes. The bench is what
  compares the two starts on current code.

### What this does not clear

- **The inrush of a board with no power control.** These nodes started at once through the parts
  that switch them today. A board without those needs its supply current measured.
- **A 14-node device.** Four more nodes start at once there. [The next
  section](#a-14-node-device-browns-out-at-once) tries one.
- **What else uses the control.** The P4 also switches nodes to tell the board's size at boot, for
  `p`, to restart them after a dip or an update, and to revive one that hangs.

## A 14-node device browns out at once

2026-12-28, `9D:6C` in one room on one supply, for
[#925](https://github.com/wowy/wartui/issues/925), on P4 3.1.6 and node 0.10.0. The first build
raised every node port in one write.

### The calibrations keep apart

Each start was heard over USB. Every node that booted calibrated once, and no two answers were less
than 0.55 s apart:

| Start | Nodes that calibrated |
| --- | --- |
| `update-nodes`, which reboots all 14 | 14 of 14 |
| P4 reset, the nodes left running | 14 of 14, in 7.2 s |
| Node supply cut for about 10 s, P4 left on | 14 of 14, in 7.2 s |
| Cold start, both cables out | 14 of 14, in 7.2 s |
| `power-cycle` of N3, and `p` on N1 during a scan | that node alone |

A scan with Bluetooth ran too: N14 held Bluetooth and reported sightings, and the others reported
Wi-Fi. **This bench did not judge whether a node was deaf.**

### Some nodes brown out as they start together

A node that browned out reset once, came up about 3 s after its power did, and calibrated with the
rest. Its heartbeats name the reset cause.

| Nodes powered | Restarts | With a brownout | Nodes that browned out |
| --- | --- | --- | --- |
| All 14 in one write | 10 | 10 | 3 to 5 each time: N5, N7 and N12 always, N14 in 8 |
| A bus of 7, then the other, 100 ms later | 2 | 2 | 3 and 4 |
| The same, 250 ms later | 2 | 2 | 3 each |
| The same, 500 ms later | 2 | 1 | 1 |
| One at a time, 20 ms apart | 4 | 0 | none |
| One at a time, 35 ms apart | 4 | 0 | none |
| One at a time, 50 ms apart | 10 | 0 | none |
| One at a time, 100 ms apart | 20 | 0 | none |
| Each alone, by `power-cycle` | 14 | 0 | none |

- **With every port raised in one write, a cold start and the supply's return did it too**, to three
  nodes and to four.
- **Seven at once is already too many**, so splitting the nodes by bus does not help.
- **The P4 powers them 100 ms apart**, five times the shortest gap tried, on 10-node devices too.
  That adds 1.3 s to a start of 14. The nodes' radios still start close together, so the P4 has each
  calibrate again.
- **The shipped build is 10 of those 20 restarts**, and a cold start on it had no brownout either. On
  it `update-nodes`, a P4 reset, that cold start, a power-cycle of N7 and a scan with Bluetooth
  calibrated or reported as in the first table.
- **Another supply was not tried**, nor a cold one.

## Not measured

- Whether the transmit tone of the calibration at boot reaches the antenna, or the one without the
  I/Q step puts anything there.
- An update running as the calibration comes due. The node then skips it, so that a cancelled update
  does not have every node calibrate at once.
- Any other room, or a cold car.
- A rule that finds a bad table without knowing the node's healthy one.
- Why nodes that calibrate at the same moment disturb each other: by radio, or through their shared
  supply. They do it without the transmit tone too.
- Channel 56 tells nothing here. One strong transmitter nearby drowns it.
