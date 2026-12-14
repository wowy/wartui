# Android app bench findings

What the benches of the phone app measured. `docs/android-terminal-findings.md` holds the earlier
benches of the link drivers under a terminal.

## USB

Measured on 2026-12-14 for #537, on a Pixel 8 (`shiba`, Android 17, build `CP4A.261205.008.B2`)
against device `E6:A0`, a 10-node carrier on its own supply, bridge firmware 3.1.2 and node firmware
0.8.1. The phone's port went to the device's DATA port. Every capture was Wi-Fi only. The figures
come from the captures' own counters and the phone's log.

### Android's question

- **At the first plug Android offered two apps**, Wartui and another that names the same USB chip.
  The operator picked Wartui, "always".
- **With "always" picked, no later plug asked anything.** Android granted the device and started the
  activity within 0.2 s of listing the device, with the screen off too.

### A replug keeps the device id

`UsbDevice.deviceId` comes from the device's path on the bus. The phone's USB bus goes away with the
cable, so a replugged device was `/dev/bus/usb/001/002` each time, with the id it had.

At `25875793` the app told a replug by that id. It took the device for one it had already tried, and
the link stayed down until the operator tapped CONNECT, about 4 minutes later. The capture and its
service ran on meanwhile, and CONNECT brought the link back into the same capture.

At `b093706a` the app numbers the plugs itself. Three replugs in one capture came back with no
touch:

| Replug | Cable out | Link back after Android listed the device | Screen at the replug |
|---|---|---|---|
| 1 | 10.7 s | 0.7 s | on for 0.8 s |
| 2 | 11.5 s | 0.6 s | off |
| 3 | 2.9 s | 0.2 s | on for 0.3 s |

**What the nodes hear while the cable is out is lost.** The gap of about 4 minutes cost 104 batches,
and the three short ones 36 together. `dropped` stays 0, since it counts only rows the phone did not
save.

### USB against Bluetooth

Two captures back to back, each compared over its 29 minutes with the screen off and the link up:

| | USB | Bluetooth |
|---|---|---|
| Mean battery current | 162 mA | 156 mA |
| Median battery current | 151 mA | 148 mA |
| Battery over the whole capture | 75% to 73% | 72% to 71% |
| Frames from the device | 7,992 | 7,851 |
| Wi-Fi sightings | 1,327 of 167 networks | 1,233 of 164 networks |
| Garbled frames, lost batches | 0, 0 | 0, 0 |

The samples spread by 52 to 64 mA around their means, so the 6 mA between them says nothing. Neither
link was near its limit, so this does not measure the most either can carry.

### Three garbled frames at a scan's start

One of the two USB captures garbled three frames, all within 5 s of its start. Three nodes (N3, N6
and N10) each show one batch lost inside 0.13 s, about 3 s after the start and just after a burst of
the device's log, so the three frames were sightings. The device counted no drop and no UART error.
Nothing else in that capture was garbled, the replugs included, and the other USB capture garbled
nothing in 8,520 frames up to its unplug. The cause is not known.
