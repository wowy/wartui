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

### Connecting by itself

At `501b5e97` the app connects to a device Android already allows. The operator cleared the stored
"always", plugged in, and picked it again when Android offered the two apps. Each time below the
link came up with no tap:

| When | Device announced after the app listed it |
|---|---|
| Android opened the app from its offer | 0.10 s |
| The app was closed and opened again with the cable in | 0.09 s |
| A replug, after DISCONNECT | 0.04 s |

After DISCONNECT the app went to the background and came back with the cable still in, and it stayed
disconnected. No launch above started a Bluetooth connect, since the link used last was USB.

**USB replaces the Bluetooth connect at launch.** The app was closed while connected over Bluetooth,
and the cable plugged in. Android opened the app, which began its Bluetooth connect. USB replaced it
about 20 ms later, and the device announced itself 0.10 s after the app listed it. No error and no
pairing request showed.

### Refusing, and no Bluetooth permission

- **A refused replug is recovered by CONNECT.** With no "always" stored, Android asked again at a
  replug during a capture. The operator refused twice and accepted the third time, and the link was
  back 0.4 s later in the same capture.
- **Accepting Android's offer after refusing the app's question brings the link back**, at
  `440bd4dc`. With no "always" stored, a replug during a capture raised both, 1.1 s apart. The
  operator refused the app's question, then accepted the offer, and the capture ran on with no tap:
  612 rows written, 0 dropped.
- **A refusal reaches the app through the intent's identifier**, which Android keeps on the answer.
  CONNECT, refused, showed `Android's permission was refused`, and a Bluetooth permission prompt
  showed afterward.
- **A capture over USB needs no Bluetooth permission.** With Nearby devices off, a capture ran 7 min
  51 s, 6 min 12 s of it with the screen off. The device's reports came every 5 s throughout, and
  3,602 rows were written with 0 dropped.

Not run: a second phone trying the device over Bluetooth while this one holds it over USB.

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

Five more USB captures of about 16 s each, started one after another on a link already up, showed no
garbled frame on the phone's screen. Neither did one of 5 s, started 39 s after a fresh connect.

## Phone Wi-Fi scans

Measured on 2026-12-17 for #750, on the same Pixel 8 (`shiba`, Android 17, build
`CP4A.261205.008.B2`) with the bench build, against a 10-node device over Bluetooth. Every capture
was Wi-Fi only, with `phone Wi-Fi` on. The phone lay still on a desk and on AC power throughout. The
figures come from the bench's `wifi` lines, one per results broadcast, and from the captures (`wartui
analyze` and read-only queries). They are counts and ages, never networks.

| Run | Throttling | Screen | Length | Scans a minute | Wartui's own | Gap between scans |
|---|---|---|---|---|---|---|
| a | on | on | 16 min | 8.5 | 1.9 | own every 32 s, the system's about every 7 s |
| b | off | on | 10 min | 17.7 | 17.7 | 3.4 s, back to back |
| c | off | off | 28 min | 15.8 | 15.8 | 3.8 s, back to back |

| Run | Results a minute | 2.4 GHz | 5 GHz | 6 GHz | Age at arrival, p50 / p95 / max | Refused as stale |
|---|---|---|---|---|---|---|
| a | 397 | 2,720 | 3,420 | 269 | 95 / 171 / 253 ms | 0 |
| b | 920 | 3,407 | 4,496 | 1,323 | 116 / 243 / 302 ms | 0 |
| c | 847 | 8,811 | 10,988 | 3,594 | 636 / 667 / 780 ms | 0 |

### Every result of a scan carries one stamp

- **The results of one broadcast differ in age by 2 ms at most.** This phone stamps every result
  when its scan ends, not when its channel was heard. The issue's worry, a long tri-band scan's
  first channels arriving past 5 s, does not arise here.
- **So a result's true heard time is uncertain by the scan's length**, about 3.4 s for a full
  tri-band scan on this phone, and the stamp is that scan's end.
- **No result arrived older than 0.8 s**, far inside the feed's limit, 5 s at the time.
- **With the screen off, results arrive about half a second later** (p50 636 ms against 116 ms),
  and still nowhere near the limit.

### Throttling

- **Throttled, Wartui's own scans ran one every 32 s and none was refused.** No broadcast in any
  run reported a failed scan except one in run c.
- **With the screen on, the system scanned about every 7 s of its own accord**, and Wartui took
  those too. Most of them skipped 6 GHz: only 31 of run a's 137 broadcasts held a 6 GHz result, 16
  of them Wartui's own.
- **With throttling off, Wartui scanned back to back**, each scan starting as the last one's
  results arrived. Every scan covered all three bands, and the system's own scans stopped showing
  separately. 6 GHz results rose from 17 a minute to 132.
- **The rows a capture stores rose far less than the results.** The phone stored 81 rows a minute
  in run a and 88 in run b. A network already recorded is held back for 60 s unless it comes in
  markedly stronger (`docs/sources.md` § "Deduplication"), and the phone stood still. More scans pay
  while moving, where each network is in range for seconds; no drive was benched.

### What the phone adds

- **Run a**: the phone recorded 125 networks, 12 of them at 6 GHz, which no node hears. 19 networks
  were the phone's alone. Every phone row was placed, by the phone's location.
- **Security agrees with the nodes'.** Of the 106 networks both the nodes and the phone heard in run
  a, every one got the same `AuthMode` token from each.
- **6 GHz is scanned on its preferred scanning channels only.** That is Android's rule for an
  ordinary app (`ScanRequestProxy.startScan`), so a 6 GHz network on another channel may go
  unheard.

### Screen off

- **Run c scanned steadily for 28 minutes with the screen off**, 15 or 16 scans every minute, with
  no gap over 4.2 s.
- **The phone was on AC power, so Android's deep idle never began.** Deep idle refuses a scan
  (`WifiServiceImpl.startScan`), and an unplugged phone parked with its screen off enters it. This
  bench does not measure how soon.

### A Galaxy Z Flip 8 stamps each result when it hears it

Measured on 2026-12-29 for #945, on a Galaxy Z Flip 8 (SM-F776U1, Android 17) with a bench build of
`main` at d23cab30. It was a parked phone-only capture of about 2.5 minutes, with the screen on and
scans not throttled. The feed refused a sighting older than 5 s. The figures cover 22 broadcasts,
about 6.6 s apart.

| Results | Taken | Refused as stale |
|---|---|---|
| 966 | 425 | 541 |

| Age at arrival | |
|---|---|
| Newest in a broadcast | about 0.06 s |
| Oldest in a broadcast, median / max | 6.4 / 6.8 s |
| p95 at 2.4 GHz, median over the broadcasts | 6.4 s |
| p95 at 5 GHz | 6.3 s |
| p95 at 6 GHz | 1.3 s |

- **The ages spread over the whole scan**, 6 to 7 s, so this phone stamps a result when it hears it.
  It appears to scan 2.4 GHz first and 6 GHz last.
- **None of its 274 results at 2.4 GHz was stored.** Each was past 5 s when its broadcast arrived.
- **A Pixel 8 beside it, on the same build, had none of 2,372 refused.**
- **So the limit is 30 s, and a sighting is placed where the phone was when it heard it**
  (`docs/sources.md` § "Through the engine"). Placed where the phone is at the scan's end, a result
  6.8 s old would be about 200 m off at highway speed.

## Phone Bluetooth scans

Measured on 2026-12-22 for #751, on the same Pixel 8 against device `E6:A0`, ten nodes, linked over
Bluetooth (MTU 247, 2M PHY, 48.75 ms). Every capture was WIFI + BT with `phone Wi-Fi` on. The phone
stood still on AC power. The app was the bench build of `phone/bluetooth-source`, and the
low-latency figures come from the same build with its scan mode changed.

### What the scan does to the link

| Capture | Bluetooth sightings a minute | Lag, median of 5 s peaks | Lag, worst | Lost |
|---|---|---|---|---|
| Switch off, screen on, 3 min | 71, from a node | 102 ms | 280 ms | 0 |
| Switch off, screen off, 2.5 min | 86, from a node | 117 ms | 287 ms | 0 |
| Balanced, screen on, 5 min | 73 | 113 ms | 463 ms | 0 |
| Balanced, screen off, 4.5 min | 80 | 112 ms | 331 ms | 0 |
| Low latency, screen on, 2.5 min | 76 | 127 ms | 243 ms | 0 |
| Low latency, 59 min, screen off for most of it | 82 | 121 ms | 422 ms | 0 |

"Lost" covers batches missing from a node's sequence, records the device dropped, rows the phone did
not save, and bytes resynced or dropped on the link.

- **The link kept up in both modes.** No 5 s peak reached 500 ms, the line a Bluetooth host is
  behind at.
- **The link's top speed under a scan is not measured.** That needs firmware that floods the link.
  A capture here carried about 6 frames a second.
- **Low latency brings more results, not more sightings.** It gave about 1,000 results every 10 s
  and balanced 550 to 950, but a device already recorded is held back for 60 s
  (`docs/sources.md` § "Deduplication"). So the app scans in balanced.
- **The phone hears about as many devices as a node, or a few less.** In the first 150 s of a capture
  a node heard 89 and 113 devices, and the phone 85, 87 and 89. The phone leaves out the devices
  paired with it.
- **The fleet's Wi-Fi did not rise** with the Bluetooth node back on Wi-Fi: 149 sightings a minute
  with the switch off, 144 with it on. The phone stood among the same networks throughout, and no
  drive was benched.

### Android's limits on a scan

- **An unfiltered scan stops at screen-off and a filtered one does not.** A throwaway app ran both
  at once. With the screen on their counts were identical. With it off the unfiltered one heard
  nothing, and the filtered one kept its rate.
- **After 5 minutes Android slows a scan.** That app's filtered scan fell from about 1,100 results
  every 10 s to about 800. The app restarts its scan every 4 minutes, and the rate held across
  each restart, screen on and off.
- **Results reach the app's source within 0.31 s**, about 140 ms at the median, against a feed limit
  of 5 s. None was stale.
- **Few results have no signal strength.** Results refused for that, or for an address that is none,
  were 0.12% of 17,089 in low latency, and 0.005% to 0.075% in two balanced captures.

### When the phone cannot scan

- **Location off is reported at once.** The app read `phone Bluetooth radio off` within 0.4 s of
  location going off mid-capture, and the phone recorded devices again once it was back on.
- **Turning off the app's Bluetooth permission ends the capture.** Android kills an app whose
  permission is revoked. What was recorded is saved, and the app opens to `ALLOW BLUETOOTH`.
- **The scan never stopped by itself.** In the 59-minute capture no two of the phone's sightings
  were more than 20 s apart. A scan that falls silent without an error was not seen, and could not
  be brought about.

## Phone cell towers

Measured on 2026-12-25 and 2026-12-26 for #908 with the bench build, on the same Pixel 8 (Android
17) with one SIM, and on a Galaxy S20 FE (Android 13) with none. Both lay still on a desk,
except on one 32-minute drive with the Pixel 8 and device `9D:6C`, fourteen nodes, in WIFI. The
link's figures come from captures against device `E6:A0`, ten nodes, over Bluetooth. The rest
needs only the phone's own radio, and some of it was run over the app's simulated link. The
figures come from the bench's `cell` lines, one per request, and from the captures' rows. They are
counts, technologies and milliseconds, never a cell.

### How often Android has a new cell

The app asks every 2 s. A request answered from Android's cache brings no new stamp.

| Phone | Power | Screen | Requests | With a new stamp | Gap between new stamps, p50 / max | Age at arrival, p50 / max |
|---|---|---|---|---|---|---|
| Pixel 8 | charging | on | 26 | 21 | 2.0 / 4.0 s | 16 / 1,553 ms |
| Pixel 8, driving | charging | on | 948 | 744 | 2.0 / 10.0 s | 16 / 180 ms |
| Pixel 8 | charging | off | 26 | 5 | 10.0 / 10.1 s | 20 / 22 ms |
| Pixel 8 | battery | on | 48 | 10 | 10.0 / 10.0 s | 17 / 22 ms |
| Pixel 8 | battery | off, 6 min | 181 | 36 | 10.0 / 11.9 s | 19 / 734 ms |
| S20 FE, no SIM | charging | on | 26 | 19 | 2.0 / 4.0 s | 6 / 789 ms |

- **Android refreshes its cells every 2 s only while charging with the screen on**, and every 10 s
  otherwise.
- **On Wi-Fi and not charging, the screen alone does not bring the 2 s rate.** On 2026-12-29 a
  Pixel 8 and a Galaxy Z Flip 8, both just plugged in with the screen on, refreshed every 10 s.
  Android's phone service held both as not charging and on Wi-Fi. Off Wi-Fi a few minutes later, both
  refreshed every 2 s, with some gaps of 4 s. Whether it then held them as charging was not read.
- **The app asks every 2 s all the same.** An answer from the cache takes a few milliseconds, and
  asking often is what brings a new cell in soon after its stamp at the slow rate.
- **No result arrived older than 2 s**, and none was refused as stale, against a limit of 5 s at the
  time. The oldest, 1.9 s, came as airplane mode went off.
- **Deep idle does not stop it.** The Pixel was in deep idle by the end of the 6 minutes on
  battery with its screen off, and the rate had held throughout.

### Which cells have a full identity

- **The registered cell did, every time**, and it was on LTE in every answer.
- **No neighbor did**, LTE or 5G, on either phone, so a parked phone records one cell. The drive's
  answers held up to 13 neighbors each, 1,047 in all, and none had one.
- **A phone with no SIM hears cells too.** The S20 FE camped on one tower and recorded it, placed
  and with its operator's name.
- **GSM, WCDMA and a registered 5G cell were not heard**, so none was measured. Nor were two SIMs.

### What it does to the link

One 3-minute WIFI + BT capture each, with `phone Wi-Fi` on, on battery with the screen on:

| `phone cell` | Frames | Lag, median of 5 s peaks | Lag, worst | Lost |
|---|---|---|---|---|
| On | 1,279 | 119 ms | 252 ms | 0 |
| Off | 1,199 | 115 ms | 272 ms | 0 |

"Lost" is as in [§ "What the scan does to the link"](#what-the-scan-does-to-the-link). The source
costs the link nothing that shows.

### What a capture stores

Parked, a capture stores its one cell about once a minute: 4 rows in 4 minutes, 60 to 64 s apart,
each placed and each with its operator's name.

The drive was captured with a margin of 5 dB for a stronger cell. It stored 75 rows for 9 cells over
about 29 km, 2.4 a minute, each placed and named: 9 first sightings, 23 after the 60 s window, and
43 for a cell 5 dB stronger. The same rows under a wider margin:

| Margin | Rows | Cells whose exported position moves | Farthest move |
|---|---|---|---|
| 5 dB | 75 | - | - |
| 6 dB | 63 | 2 of 9 | 281 m |
| 8 dB | 50 | 5 of 9 | 394 m |
| 10 dB | 49 | 3 of 9 | 281 m |
| None, the window alone | 35 | 6 of 9 | 1,348 m |

- **A wider margin is not worth its rows.** It saves at most 40 in 32 minutes, beside 50,275 Wi-Fi
  sightings, and exports some cells from where they were heard weaker.
- **This drive cannot show a narrower one**, since the capture holds only what 5 dB let through. One
  could export a cell from a sighting at most 4 dB stronger than the window's best row.
- **A long stop was not measured with the phone in a car.** The drive was under 5 km/h for 12 s in
  all. On the desk no row came sooner than the 60 s window.

### The margin for a stronger cell

Measured on 2026-12-29 on a Galaxy Z Flip 8 (Android 17) and the Pixel 8 side by side, parked, in
19-minute phone-only captures. The bench build recorded every cell sighting, weaker ones included,
and the rule was replayed over the rows at each margin. "Extra" is the rows beyond those the 60 s
window records by itself.

| Margin | Flip rows | Flip extra | Pixel rows | Pixel extra |
|---|---|---|---|---|
| Every sighting | 495 | - | 486 | - |
| 0 dB | 95 | 74 | 144 | 124 |
| 1 dB | 43 | 22 | 37 | 17 |
| 2 dB | 32 | 11 | 25 | 5 |
| 3 dB | 25 | 4 | 20 | 0 |
| 5 dB | 22 | 1 | 20 | 0 |
| None, the window alone | 21 | 0 | 20 | 0 |

- **The margin is 1 dB** (`HOST_DEDUP_GAIN_CELL_DB`). The stored signal is in whole dBm, so 1 dB
  records every sighting stronger than the window's best, and a cell whose sightings are all placed
  is exported from where it was heard strongest. A margin of M dB can miss that by M - 1 dB.
- **It costs about one more row a minute, parked.**
- **0 dB adds only repeats at the best strength**, and the export keeps the earliest of equals.
- **The signal moves with the phone still.** On the cell each heard most, readings spread over 10 dB
  on the Flip and 8 dB on the Pixel. From one reading of a cell to its next, over all
  of them, the signal moved 1.2 and 0.4 dB on average, and 9 and 5 dB at most.
- **No drive measured 1 dB.** Its rows on the road, and how far a wider margin moves a position
  there, are not known. A phone gives a new reading every 2 s at best, so a cell can add at most 30
  rows a minute.
- **Only LTE was heard**, as on the earlier bench, and only the registered cell had an identity.

### When the phone cannot hear

- **Airplane mode, and location off, each show as `can't scan` in the Scan tab's line**, and the
  source ran again once each was back.
- **After airplane mode the modem took 12 s to answer.** Its requests failed until then, and the
  line read `waiting` for the last 2 s.
