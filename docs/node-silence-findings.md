# Node silence findings

Bench record for [#877](https://github.com/wowy/wartui/issues/877), 2026-12-24: does a listening
node transmit, and what stops it?

**In station mode a node acks every frame sent to its address. In `WIFI_MODE_NULL` it acks none, and
it hears as much.**

## The bench

- The nodes: XIAO ESP32-C5s in a 10-node device, running throwaway builds of node 0.8.5 with
  `esp-radio` 1.0.0-rc.0 and `esp-wifi-sys-esp32c5` 0.4.0. The scan was stopped, so nothing moved
  their channel.
- The sender: a bare ESP32-C5 beside the device, at 2 dBm. It sent unicast data frames to each
  node's station address and to a made-up one that nothing should answer.
- An ack was counted two ways: the driver's transmit status for each frame, and ACK frames sniffed
  on the sender's own channel.

The driver's status is wrong now and then. It called about 0.3% of the frames to the made-up address
acked, with no ACK frame sniffed. A lone success without an ACK frame is that error.

## Station mode acks, NULL mode does not

Channel 6, one node stepping through the four phases, promiscuous mode on for half of each:

| Mode | Cap | Acked | ACK's mean RSSI |
| --- | --- | --- | --- |
| Station | 2 dBm | 398 of 398 | −40 dBm |
| Station | none (20 dBm) | 463 of 463 | −20 dBm |
| NULL | 2 dBm | 0 of 307 | |
| NULL | none | 0 of 328 | |

The cap reaches the acks: they arrive 20 dB weaker with it. It does not stop them. Promiscuous mode
makes no difference.

Channel 36, one node per mode, the same image but for the mode, over a minute:

| Mode | Acked |
| --- | --- |
| Station | 4,393 of 4,393 |
| NULL | 0 of 3,727 |
| NULL, with the two driver functions wrapped | 0 of 3,756 |

An earlier channel 36 run counted no acks in any mode, the station included, and proved nothing. Its
nodes tuned once, before Bluetooth was brought up. Tuning again from the main loop brought the
station's acks back. The cause was not looked into; the node tunes before every dwell.

## The match bit says which

The MAC answers a frame when its receiver address matches an interface's filter. Bit 16 of
`0x600A4060 + 8n` turns matching on for interface `n`. Read once a second through every run above,
the station's bit was set in station mode, and all four were clear in NULL mode.

## A boot acks too, until the functions are wrapped

`WifiController::new` always starts a station, so a node that then switches to NULL mode has a gap at
each boot. Nodes rebooting every 7 s under constant unicast traffic on channel 1:

| Build | Reboots | Frames not acked | Acked, with an ACK frame sniffed |
| --- | --- | --- | --- |
| NULL mode | 30 | 1,840 | 7 |
| NULL mode, wrapped | 30 | 1,763 | 0 |

A wrapped build left in station mode, with no switch to NULL, acked nothing with an ACK frame behind
it in 1,883 frames. So the wrap holds on its own.

The wrap relies on the driver's own function names. A build with one of them misspelled fails to
link, so a driver release that renames one cannot remove the wrap silently.

## Reception

Two 45 s sweeps with Bluetooth, before and after four nodes were moved to the wrapped NULL build.
Mean management frames a dwell on the moved nodes' busier channels:

| Channel | Station | NULL |
| --- | --- | --- |
| 1 | 20.1 | 19.8 |
| 6 | 12.5 | 15.5 |
| 36 | 4.2 | 4.4 |
| 40 | 10.0 | 8.1 |
| 44 | 3.9 | 3.9 |

The fleet heard 88 networks before and 98 after. The node holding the Bluetooth scan heard 23
advertisers before and 21 after, so the scan does not need the station.

## Node 0.8.6 in the device

The rest ran on node 0.8.6 and P4 3.1.3, the builds that carry the change.

**A scanning node is silent.** N1 scanned channels 1, 36 and 40 while the sender addressed it on
channel 1, 40 s for each firmware:

| Node firmware | Acked | ACK frames sniffed |
| --- | --- | --- |
| 0.8.5 | 198 of 439 | 198 |
| 0.8.6 | 1 of 380 | 0 |

**It fails closed.** Four nodes ran builds with one failure forced in each:

| Forced to fail | Result |
| --- | --- |
| The switch to NULL mode | `radio-off` from its first heartbeat, no channels |
| The power cap | the same |
| The match-bit check, at boot | the same |
| The match-bit check, during a scan | `radio-off` in place of its next dwell; another node reported all seven of its channels within 4.5 s |

All four heartbeated throughout, sent no sightings once off, took an update over the bus and
scanned normally after it. The terminal showed `radio off`.

**The fleet hears what it did.** In 45 s sweeps with Bluetooth, ten 0.8.6 nodes heard 101 and 90
networks and 34 Bluetooth advertisers each time, against 88 and 23 on 0.8.5. In the first of them
N6 heard nothing on channel 153. It heard 6.6 frames a dwell there after a restart, against 6.8 on
0.8.5. N7 did the same on channel 48 under 0.8.5, so this is the
[deaf channel](../crates/wartui/README.md#a-node-deaf-on-a-channel) a node can start with, not the
mode.

## Not measured

- Whether the PHY's transmit calibration at boot puts any signal on the antenna. It sends no frame,
  and this bench hears only frames.
- Responses to anything but unicast data, such as an RTS or a Bluetooth scan request.
