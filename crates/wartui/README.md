# wartui — the CLI and the view

The clap CLI and the ratatui view. Both are front ends over `wartui-core`, which decides what
wartui does with the device and is tested without a terminal.

This is the operator's manual. The root [`README.md`](../../README.md) is the short version.

## Getting started

Power the device through its POWER port and connect its DATA port to the computer, or pair it over
Bluetooth ("The Bluetooth link"). Then `wartui run` captures and shows it live, and `wartui
export` or `wartui upload` takes the capture on. The root README's
[§ "Getting started"](../../README.md#getting-started) has the install steps. A new or broken
device is set up by "Building or recovering a device".

## Updating

Run `wartui update-device`, then `wartui update-nodes`. A device on another major takes nothing
but its update, and an updated device gives channels only to nodes on its own major and minor, so
update the device first and bring the nodes up to it. "Updating the device" and "Updating over the
air" have the detail. The phone app's UPDATE does the same, in the same order.

## Words wartui uses

| Word                | Means                                                                                     |
|---------------------|-------------------------------------------------------------------------------------------|
| device              | The box: a main board and its nodes                                                       |
| node                | One Wi-Fi and Bluetooth scanner in the device                                             |
| slot label          | Where a node sits, `N1` to `N14`, printed under its USB-C port; every screen names it so  |
| capture             | One `wartui run`, kept in one `.db` file                                                  |
| channels            | The Wi-Fi channels the device splits across its nodes: `all`, `us` or `eu`               |
| share               | The channels one node holds                                                               |
| DATA, POWER, QWIIC  | The device's ports, by their labels on the case                                           |
| node state          | `alive`, `stale`, `not found`, `radio off`, `starting`, `no heartbeat`, `needs update`, `newer firmware`, `deaf on 48` or `rebooted xN`; "Reading the node blocks" says what each means |
| source              | A receiver on the host beside the nodes, such as `phone Wi-Fi` or `Pager Bluetooth`; "Reading the node blocks" says what the footer shows of it |

## Commands

`run` is the default, so the subcommand can be left off.

| Command         | What it does                                                                          |
|-----------------|---------------------------------------------------------------------------------------|
| `run`           | Capture with the device and watch it live                                             |
| `export`        | Write a capture as gzipped WiGLE CSV files                                            |
| `analyze`       | Summarize a capture and what it lost; see "Analyzing a capture"                       |
| `upload`        | Upload a capture to WDGWars and WiGLE; see "Uploading"                                |
| `sniff`         | Print every record the device's nodes send, decoded, a line per sighting              |
| `status`        | Ask the device for its counters and uptime                                            |
| `reset`         | Reboot a device that has stopped answering                                            |
| `power-cycle`   | Switch one node off and on; see "Power-cycling a node"                                |
| `fan`           | Read or set the device's lid fan duty; see "The lid fan"                              |
| `channels`      | Read or set the channels the nodes scan; see "Setting the channels"                   |
| `scan`          | Start or stop the device's scan, or show it; see "The scan"                           |
| `sd`            | Show or format the device's microSD card, its log, speed and files; see "The SD card" |
| `sd-log`        | Print the SD card's log files as text; see "Reading the SD log"                       |
| `ports`         | List wartui devices, nodes and USB serial ports plugged in, and the address of each   |
| `flash-nodes`   | Flash node firmware onto every node plugged in over USB; see "Flashing the nodes"     |
| `update-device` | Update the device's firmware over its link; see "Updating the device"                 |
| `update-nodes`  | Update node firmware through the device; see "Updating over the air"                  |
| `bluetooth`     | `pair` this PC, `forget` it, or let phones link; see "The Bluetooth link"             |

`sniff` names each record by the slot it came from, as the node blocks do, and each heartbeat by
the node's address. A heartbeat's fields read as `sd-log` prints them (see "Reading the SD log"),
and `--verbose` adds the node's own bus counters under it: the nonzero fault counts since boot, or
`bus clean`, then its longest interrupt handler and DMA settle. It also prints a `# status` line
every 10 s: a connection that has sent nothing for 10 s asks for one, since the P4 stops writing
to a host it has not heard from in 15 s.
wartui and the device both know a node by its slot, which every record it sends carries. Its
address comes from its heartbeat. A slot whose heartbeat names another address holds another
board, swapped while the device was off, and starts afresh.

`run` takes:

| Flag                    | Default     | What it is                                             |
|-------------------------|-------------|--------------------------------------------------------|
| `--db PATH`             | dated       | New file for the capture; an existing one is refused   |
| `--device PATH\|MAC`    | detected    | Which board the device is, by path, address or `00:08` |
| `--link usb\|bluetooth` | `usb`       | How to reach it; see "The Bluetooth link"              |
| `--lat` `--lon` `--alt` | —           | A fixed test position; the capture is never uploaded   |
| `--gps PATH\|device`    | detected    | An NMEA port, or `device` for the device's alone       |
| `--no-gps`              | off         | Read no receiver, the device's included                |
| `--gps-baud N`          | detected    | Line rate of that receiver                             |
| `--gps-max-age S`       | `5`         | How old a fix may be before falling back               |
| `--sim N`               | —           | Run fake nodes instead of a device; see below          |
| `--record-raw`          | off         | Also keep the undecoded bytes of every frame           |
| `--keep-deaf`           | off         | Never recalibrate a node deaf on a channel             |
| `--notes TEXT`          | —           | A note about this run, stored with the capture         |
| `--scan wifi\|wifi-bt`  | asked       | The scan type, which holds for the run; see below      |
| `--config PATH`         | per-OS path | See "Config file"                                      |

`--sim` also runs three simulated host sources beside the fake nodes: 6 GHz Wi-Fi and cell towers,
which no node hears, and Bluetooth advertisers. In a `wifi-bt` run the Bluetooth source has the
run's Bluetooth, so the fake nodes scan Wi-Fi alone.

Without `--scan`, `run` asks for the scan type in a pop-up before it connects to the device or
creates the capture file; see "Picking the scan". `wifi-bt` gives one node Bluetooth (see
"Bluetooth"). Quitting at the pop-up creates no capture and sends the device nothing.

The device's GPS rate has no flag; it has a settings row and a config key, see "Config file". The
channels have a command, `wartui channels`, and a settings row; see "Setting the channels".
`--log-file PATH` is global; see "When nothing arrives".

### When the disk runs short

A capture leaves 256 MB of its disk free, so it can always write its last batch, its end time and
its summary. `run` checks the free space every 5 s:

| Free space              | What happens                                                                                |
|-------------------------|---------------------------------------------------------------------------------------------|
| Under 256 MB at launch  | `run` refuses to start and creates no file                                                  |
| Under 1 GB              | The footer says `disk 812 MB free: the capture stops at 256 MB`                             |
| Under 256 MB            | The capture stops itself, as `q` would stop it                                              |
| A write finds none left | The capture stops itself within 5 s and says `stopped: disk full`, whatever is free by then |

A capture that stops itself leaves the view up. A ` capture stopped ` box opens over it, in place of
any pop-up, and says why: `stopped: disk nearly full, 254 MB free`. It reads `saving…` until the
last batch is written, then gives the rows written, any rows not saved and the file. The device is
free from then on. `q`, `Esc` and `ctrl-c` leave, and other keys do nothing. The terminal then
prints `Stopped: disk nearly full, 254 MB free` above the lines every run ends with.

The check comes every 5 s, so another program that fills the disk faster than that can still cost
the capture its last rows and its end time. Where the free space cannot be read, only a failed write
stops the capture.

### Exporting

A capture holds one run. Each run names its capture for the second it started:
`wartui-2026-09-18-14-30-07.db`. The date is in ISO order whatever the locale, so captures sort in
the order they were made and `export` can pick the newest. `run` refuses a `--db` that exists rather
than adding to it, so every export, analysis and upload covers exactly one run.

When a run ends it prints `Capture written to PATH`. If any row was lost, the next line counts them,
`1,204 rows not saved`, with `: the disk filled up` when the disk did. The count adds the footer's
two, the failed writes and the full write queue. A capture that stopped itself says why first; see
"When the disk runs short". The last lines give the commands to run next:
`Export it with: wartui export`, and `Upload it with: wartui upload` when the capture holds a GPS fix
and is no test data. Both repeat the run's `--db` and `--config` when it was given them,
quoting a path with a space or an apostrophe.

`export` writes the [WiGLE v1.6 format](https://api.wigle.net/csvFormat.html), gzipped:

| Flag                  | Default                     | What it is                          |
|-----------------------|-----------------------------|-------------------------------------|
| `--db PATH`           | newest in this directory    | The capture to read                 |
| `--out PATH`, `-o`    | the capture's name, .csv.gz | Where to write; `.gz` is added      |
| `--recapture SECONDS` | `3600`                      | How wide each row's window is       |
| `--config PATH`       | per-OS path                 | Where to read the excluded SSIDs    |

So `wartui export` alone exports the run that just ended, `wartui-2026-09-18-14-30-07.db` to
`wartui-2026-09-18-14-30-07.csv.gz`. A derived name is never overwritten, since that file may be the
export already uploaded; name it with `--out` to overwrite it on purpose. The check runs before the
capture is read, so a file at the single name or the first split name (`-1.csv.gz`) refuses the
export, even one that would not split. `--out tonight.csv` writes `tonight.csv.gz`. No name an
export writes is ever the capture itself, under `--out` or not. The export is a view over the
capture, so it can be re-run after a decoder fix, for last week's run, or during a capture.

**A large export is split**, as an upload is: past 35 MB of CSV it goes in several files of at most
35 MB each, `wartui-2026-09-18-14-30-07-1.csv.gz`, `-2`, and so on, so each file fits both sites'
limits for an upload by hand. Each file holds the sightings after the one before it, so a network
heard in two files has a row in each. The files appear together once all are written, or none do. An
export under `--out` that replaces one split differently leaves the earlier export's other files in
place.

`--recapture` writes one row per network per window: its strongest positioned sighting, with
`FirstSeen` from the window's first sighting. WDGWars skips a re-scan of a MAC by the same user
within an hour from scoring, though its GPS may still refine the entry. The default matches: a
re-hearing within the hour can still improve its row's position, and one past it is a new row.
`--recapture 0` writes one row per network. On finishing, `export` prints exact counts to standard
error, led by the sightings and the rows they fold into and the files written,
`812,345 sightings, 81,234 rows (deduped) written to wartui-2026-09-18-14-30-07.csv.gz`, or
`written to 3 files:` and a line for each. Then come distinct Wi-Fi networks (per band) and
Bluetooth devices, sightings of each, rows of each, sightings by position source, what each node
heard, and the capture's span. These totals cover accepted Wi-Fi, BLE and cell sightings, including
those without a position. The bands are 2.4 and 5 GHz, then `6 GHz` and `other` only when a capture
holds some: a source beside the nodes, such as a phone's Wi-Fi, can hear 6 GHz, and `other` counts
networks heard with no known frequency. A capture with such a source adds a `sources` block after
the nodes, the sightings each source heard, the nodes first:

```
  sources    nodes        wifi 3,900,112  ble 112,233
             phone Wi-Fi  wifi 1,204
```

A capture that holds cell towers says how many of the rows are theirs,
`81,234 rows (deduped), 120 from cells`, and adds a `Cell` line under `BLE`,
`87 cells  1,430 sightings  120 rows`. A source that heard them shows `cell 1,430`. A cell's `MAC`
column is its network, area and cell ID, `00101_1234_56789`, and its `Type` is `GSM`, `WCDMA`, `LTE`
or `NR`.

Every source competes for a network's row, so the strongest positioned sighting wins whoever heard
it, and a network only a phone heard is exported like any other. A 6 GHz row's `Channel` is its own
channel number and its `Frequency` its center, `37` and `6135`, as WiGLE's format defines them.

A capture made with `--sim` or `--lat`/`--lon` still exports, with a warning not to submit the
export anywhere. A sighting whose stored kind is neither Wi-Fi nor BLE is left out, and a note says
how many. Wi-Fi sightings with zero, broadcast or multicast addresses are also left out and counted
in a warning. They remain in the capture, but are not in the totals above. Locally administered
unicast Wi-Fi and BLE random addresses remain exportable. `export`, `analyze` and `upload` also warn
about channel-zero Wi-Fi sightings, including those with invalid addresses: the warning counts can
overlap and count sightings, not networks or rows. Channel zero alone does not exclude a sighting,
and BLE channel zero is not counted. Advertised channels outside the device's channels remain
exportable. Wi-Fi sightings of an `excluded-ssids` entry are left out too, and a note says how many;
see "Config file".

`RCOIs` holds a Passpoint access point's roaming consortium identifiers and `MfgrId` a BLE
advertiser's manufacturer identifier, both blank (NULL in the capture) when none was offered. A BLE
row's `SSID` is the name the advertiser sent, blank when it sent none. A BLE row's `Frequency` is
blank on purpose: that column is a Bluetooth "device type" code only an active
inquiry produces, and the nodes never transmit while scanning. A row whose submitting sighting has
a blank name takes a name heard elsewhere in its window: a hidden network names itself only in some
probe responses, and a BLE advertiser only in some advertisements.

### Analyzing a capture

`analyze` prints what `export` would report for a capture, then how fast sightings arrived, then
what it lost on the way in. It takes `--db`, `--recapture` and `--config` as `export` does. Reports
go to standard output and quality warnings to standard error; no output file is written. The tail
of its output, after the export summary:

```
  peak       1,842 sightings/s  41,210/min
  peak wifi  1,790/s  39,880/min
  peak ble   120/s  2,310/min
  peak by node
    N3   120/s  2,310/min
    N11  1,790/s  39,880/min
  device     1,203,551 frames received  1,300 dropped (0.1%)  1 reboot  host read 1,202,240  11 lost on Bluetooth
  queue      host-bulk  peak 245,760/245,760 bytes  1,300 dropped
  queue      node-down  peak 3,102/4,160 bytes  0 dropped
  radio link 48,210 packets  2 crc_fail  1 uart_errors  4 radio_seq_gap
  host link  bluetooth  1,244 resynced_bytes
  host       147 skipped: 140 retries  7 incompatible  0 not saved  behind ≥500 ms 31 times (worst 612 ms)  slowest commit 58 ms  queue peak 1,204
  health     under-voltage in 3 samples  throttled in 0  since boot: under-voltage  temp max 71.2 °C  battery min 3.62 V
  batches    212 lost between node and host
  buffer full wifi 18,220  ble 1,203
  loss by node
    N3   batches 12  heartbeats 699  buffer full ble 1,203
    N11  batches 200  heartbeats 2,757  buffer full wifi 18,220  supply drop
  ended      by wartui: disk nearly full
```

| Line           | What it counts                                                                  |
|----------------|---------------------------------------------------------------------------------|
| `peak`         | The most sightings in any one second and any one minute, across every node      |
| `peak wifi`    | The same for Wi-Fi sightings alone; `peak ble` for BLE                          |
| `peak by node` | The same for each node, by slot label; see below                                |
| `device`       | Frames the device received, dropped as the host fell behind, and lost on the host's link: `lost on USB`, or `lost on Bluetooth`. A capture with no device reads `none: from this host's own radios` |
| `queue`        | One of the device's queues: the most it held against its size, and its drops    |
| `radio link`   | Packets on the P4–C6 link, and its link errors that are not zero                |
| `host link`    | The link the host used, reads of the P4's host UART that saw line errors or overflows, and the C6's Bluetooth faults that rose: `resynced_bytes`, `dropped_writes`, `unbonded_kicks`, `failed_pairings`. A capture whose device never answered has only the link, and `no status reply` |
| `host`         | Frames the host read but did not save, and how the host and its capture held up |
| `health`       | Under-voltage and throttling the Pi firmware reported, temperature, battery     |
| `batches`      | Sighting batches lost between node and host; the footer's `lost`                |
| `buffer full`  | Sightings a full pending buffer refused; most reappear in a later dwell or scan |
| `ended`        | Why wartui ended the capture itself: `disk nearly full` or `disk full`          |

`peak by node` and `loss by node`, and the export summary's node list, name a node by its slot
label, one line per slot, in slot order. A capture from a device with no node slots names each
slot by its bus name (`A3`).

`supply drop` on a `loss by node` row means a node's rail reading fell 150 mV or more below its
first in the capture, even if it later recovered. `analyze` prints no figure, and
[Reading the node blocks](#reading-the-node-blocks) says why.

Peak windows slide rather than fall on clock seconds, so a burst astride a second counts once.
They are half-open: a sighting and one exactly a second earlier share no one-second window, so a
steady 1 Hz source reads `1/s`. Every stored sighting of a node's counts, including those an export
leaves out, since the figure is what came over the link. What a phone's or the Pager's own radios
heard does not. Time is the host's arrival time, so a backlog the device replays after a reconnect
counts as the burst it was on the link. Where the wall clock steps back, every window restarts and
the `peak` line says how many times `wall clock reversed`; a peak around the step is a lower bound.

Counts follow the assumptions below; `lost on USB` and `lost on Bluetooth` are approximate, and
include what the device received while it did not serve this host: a link that was down, or over
Bluetooth a USB host holding the device. The capture's first device
reply and first heartbeat per node are baselines, so what was dropped before the capture began
is not counted. `batches` and `device` print zeros, since "0 lost" is the answer. So do
`not saved`, `queue` drops, `host_uart_errors` over USB and, on a Pi, the `health` counts. A `queue` peak is
the most the queue held since the device booted, so it can predate the capture. Left out:

- the `ended` line, when the capture does not record that wartui ended it
- the `peak` lines, when the capture holds no sighting of a node's
- `peak wifi` or `peak ble`, when it holds none of that kind
- the `device` line, when the capture holds no status reply
- `peak by node`, when no node heard anything
- every line about the device's queues, its links and its nodes, when the capture has no device
- `queue` lines, when the device reports no queues
- `buffer full` figures that are zero, and the `buffer full` line when all are
- the reboot clause, when the device never restarted
- the `lost on USB` or `lost on Bluetooth` clause, when it is zero
- `host_uart_errors` at zero in a capture over Bluetooth, where that UART is not the host's link
- the `oversize (not a node's)` clause, when it is zero. It counts node records longer than any
  node of this build sends, which the device dropped and left out of `frames received`
- `host` clauses that are zero, and the `host` and `health` lines when the capture holds no host
  row; one that records failed writes still gets its `host` line
- the `health` line, when nothing could be read; off a Pi it holds the temperature and
  `battery min`, whichever the host has
- the `battery min` clause, when the host has no battery fuel gauge wartui reads: an hwmon
  `battery` or a `power_supply` of type `Battery`

The host records a `host_status` row when the capture starts, every 5 s, and at shutdown. Each
`bridge_status` row records the frames the host had read when the reply arrived. `frames
received` less `dropped` less `host read` is the `lost on` figure, to within the frames queued in the
device at the first and last reply, since a reply overtakes them. On the `host` line:

| Clause                 | What it counts                                                                 |
|------------------------|--------------------------------------------------------------------------------|
| `skipped`              | Frames read and deliberately dropped: bus resends, undecodable, incompatible   |
| `not saved`            | Rows lost because the capture's write queue was full or a write failed         |
| `(N by failed writes)` | How many of those failed writes took, as on a full disk; only when the capture records any |
| `garbled`              | USB frames that failed their checksum while the link was up                    |
| `behind`               | Samples read behind the device: from 100 ms over USB, 500 ms over Bluetooth    |
| `slowest commit`       | The slowest batch written to the capture                                       |
| `queue peak`           | The deepest the capture's write queue got                                      |

`under-voltage` and `throttled` count samples with that bit of `vcgencmd get_throttled` set now;
`since boot` lists what the last sample says happened at any time since the Pi booted.
`battery min` is the lowest voltage the battery's fuel gauge read; its current draw and charge are
stored as `battery_ma` and `battery_pct` for queries but not printed.

`heartbeats` per node is the heartbeats the capture holds. A heartbeat carries no sequence number
of its own, so a lost one is not counted. A restart is the node's sweep counter falling by half its
range or more, which resets the `buffer full` baseline.

### Uploading

`upload` sends a capture to every site it has credentials for: the [WDGWars](https://wdgwars.pl)
leaderboard and [WiGLE](https://wigle.net). `--to` names one site. A capture is uploaded after it
ends. One cut off by a crash or a power loss can be uploaded too.

`upload` builds a CSV as `export` does, gzipped, into a file per site, each site's in a directory of
its own in the system's temp directory, readable only by you. It deletes each file once it is sent
or the upload ends, then the directory. Each site is sent the file under the capture's name, as
`wartui-2026-09-18-14-30-07.csv.gz`. An upload that is killed leaves its directory,
`wartui-2026-09-18-14-30-07.<number>.upload`, for you to remove.

**A large upload is split.** Past 35 MB of CSV, each site's upload goes as several files of at most
35 MB each, `wartui-2026-09-18-14-30-07-1.csv.gz`, `-2`, and so on, under both sites' limits. Each
part is a separate upload of the sightings after the one before it, so a network heard in two parts
has a row in each. The parts go in order, back to back, each once the site has queued the one
before it. The first part that fails ends that site's upload, and its later parts are not sent. The
capture then records nothing for that site, so a rerun sends every part again, those it had queued
included.

Paste the credentials in settings (`c`), or set them under `[api-keys]` in `wartui.toml`; see
"Config file". WDGWars takes its API key (`wdgwars`). WiGLE takes the API Name and API Token its
account page gives (`wigle-name`, `wigle-token`).

```sh
wartui upload                     # the newest capture, to every site with credentials
wartui upload --to wigle          # to WiGLE only
wartui upload --db tonight.db -y  # another capture, without asking
```

| Flag                  | Default                     | What it is                                               |
|-----------------------|-----------------------------|----------------------------------------------------------|
| `--db PATH`           | newest in this directory    | The capture to read                                      |
| `--to SITE`           | every site with credentials | `wdgwars` or `wigle`: send to this site only             |
| `--recapture SECONDS` | `3600`; no dedup for WiGLE  | How wide each row's window is; given, it is every site's |
| `--config PATH`       | per-OS path                 | Where to read the settings                               |
| `--yes`, `-y`         | off                         | Upload without asking                                    |
| `--resend`            | off                         | Send again to a site that was sent this capture          |

It prints each site's summary under the site's name, led by the sightings and the rows they fold
into, `812,345 sightings, 81,234 rows (deduped)`. WiGLE's reads `143,789 sightings (no dedup)`, the
sightings it is sent, unless `--recapture` is given. Either adds `, 120 from cells` when some of the
rows are cell towers, and ends `, in 3 uploads` when it is split. Then come the same counts as
`export`, the CSV's size and its compressed size. Then it asks once for every site with something to
send: `Upload to WDGWars and WiGLE? [y/N]`, or the one site's name. Without a terminal to ask on, it
refuses before building anything unless given `--yes`. A site with no positioned rows is not sent. A
capture made with `--sim` or `--lat`/`--lon` is never uploaded to any site; `export` warns about
such a capture too. Sizes are printed in decimal units.

The sites differ in two ways:

|                | WDGWars                                               | WiGLE                                                                |
|----------------|-------------------------------------------------------|----------------------------------------------------------------------|
| Default window | 1 hour: it scores a network once an hour per user     | No dedup: it places a network from every observation                 |
| Once it queues | `upload` records the job; wdgwars.pl shows the import | `upload` records the transaction; wigle.net/uploads shows the result |

Each row sent to WiGLE carries only what its own sighting heard, so a hidden network's row can have
a blank name. A sighting with no position is left out and counted.

**Each site is sent a capture once.** Once a site has queued every part, the capture records the
upload with its jobs or transactions, and a later `upload` skips that site:

```text
WDGWars: tonight.db was already uploaded (job 42, 2026-05-01 13:34 UTC); --resend sends it again
```

Each site has its own record, so a capture sent to one still goes to the other. `--resend` sends the
whole capture again, which a decoder fix needs. `upload` writes the capture to record the upload, and
refuses before sending if it cannot. An upload that is cut off or fails partway is not recorded, so
the next one sends the whole capture.

Every site with something to send is sent to, WDGWars first, whatever happened to the other. Each
error is printed and names its site. A split upload prints each part as it goes (`WDGWars upload 2
of 3: sending 18 MB`). Once the site ends, it prints a line for each part attempted, naming its job
or transaction (`WDGWars upload 1 of 3: job 41 queued: its import shows on wdgwars.pl`), then how
many went (`WDGWars: 2 of 3 uploads sent`). `upload` exits non-zero when some part of a site's
upload was not sent, or the capture could not record it, and the last line names each such site
(`the upload to WiGLE failed`). A rerun skips each site whose upload is recorded.

#### WDGWars

The site queues the file as a job and imports it later, usually after longer than anyone waits, so
`upload` does not follow the import. Once the site has queued the job, the upload has happened, the
capture records the job, and `upload` prints:

```text
uploaded; WDGWars queued it as job 42: its import shows on wdgwars.pl.
```

Sending the file has no time limit. A refused key (with the site's reason), a file the site calls
too large and any other error status are reported in plain words and exit non-zero. Redirects are
not followed. With `--log-file`, each job the site queued is logged with its rows.

#### WiGLE

`upload` posts the file to WiGLE's upload endpoint, `https://api.wigle.net/api/v2/file/upload`,
signed in with HTTP Basic: the API Name as the user, the API Token as the password. Uploads are not
marked for commercial use: WiGLE's `donate` field is not sent. WiGLE's answer names a transaction,
and `upload` prints it:

```text
uploaded; WiGLE queued it as transaction 20261122-00017. Its import carries on; check https://wigle.net/uploads for the result.
```

WiGLE's API names no states for an import, so `upload` does not follow it, and the capture records
the transaction. A warning in WiGLE's answer is printed as `WiGLE warns: …`. Sending the file has no
time limit, and redirects are not followed. With `--log-file`, a send either site did not queue is
logged with the site, the status and the URL.

| WiGLE answers      | What `upload` says                                                             |
|--------------------|--------------------------------------------------------------------------------|
| 401                | `WiGLE rejected the API name and token`, with WiGLE's message when it sent one |
| 429                | `WiGLE has taken too many uploads today`, with WiGLE's message                 |
| `"success": false` | `WiGLE refused:` and WiGLE's message                                           |
| A redirect         | `WiGLE redirected to` and where                                                |
| Any other status   | `WiGLE answered 400:` and WiGLE's message, or its answer quoted                |

A WiGLE name without a token, or a token without a name, is refused by name
(`WiGLE needs both an API name and an API token; …`), and WDGWars still goes.

### Config file

`wartui.toml` holds settings an operator wants to stop typing every run:

```toml
excluded-ssids = ["HomeNet", "Pixel 9"]

[device]
remember = true
mac = "AA:BB:CC:DD:EE:FF"
serial = "AAAAAAAAAA"
bluetooth-address = "AA:BB:CC:DD:EE:00"
link = "bluetooth"

[gps]
rate-hz = 5
wait-for-fix = false

[pager]
screen = "awake-dimmed"

[api-keys]
wdgwars = ""
wigle-name = ""
wigle-token = ""
```

| Key                    | Default | What it is                                                                     |
|------------------------|---------|--------------------------------------------------------------------------------|
| `excluded-ssids`       | `[]`    | Wi-Fi networks never captured, matched exactly; see below                      |
| `[device] remember`    | on      | Whether wartui remembers the device; see "When nothing arrives"                |
| `[device] mac`         | —       | The device last connected to or flashed, written as `wartui ports` prints it   |
| `[device] serial`      | —       | The USB serial number of the DATA port that device answered on                 |
| `[device] bluetooth-address` | — | Its Bluetooth address, or on macOS the identifier CoreBluetooth gives it         |
| `[device] link`        | `usb`   | `usb` or `bluetooth`: how commands reach the device; see "The Bluetooth link"  |
| `[gps] rate-hz`        | `5`     | Fixes a second from the receiver read, the device's or a USB one, 1–5; settings' `gps update rate` |
| `[gps] wait-for-fix`   | on      | Whether `run` holds the scan until a receiver holds a fix; see "Positions"     |
| `[pager] screen`       | `normal` | `normal`, `awake-dimmed` or `awake-full`: the Pager's screen while `wartui-pager` runs; see [its manual](../wartui-pager/README.md#the-screen) |
| `[pager] device`       | on      | Off for the Pager's captures with no device, its Home's Link on None. `wartui run` ignores it; see [its manual](../wartui-pager/README.md#with-no-device) |
| `[pager] bluetooth`    | off     | Whether the Pager's own Bluetooth takes a WiFi + BT capture's, in place of a node; see [its manual](../wartui-pager/README.md#pager-bluetooth) |
| `[api-keys] wdgwars`   | `""`    | WDGWars API key; settings writes the empty key so there is a place to paste it |
| `[api-keys] wigle-name` | `""`   | WiGLE API Name, as its account page gives it                                   |
| `[api-keys] wigle-token` | `""`  | WiGLE API Token, as its account page gives it                                  |

wartui refuses to start on an unknown key or table, naming the file and line. A `pool` key or a
`[bluetooth]` table is refused with the command that sets it instead: `wartui channels`, or
`wartui scan start --bluetooth`, since the device keeps the channels and picks the Bluetooth node. An out-of-range value,
a malformed `[device] mac`, a `mac`, `serial` or `bluetooth-address` beside `remember = false`, or an `excluded-ssids`
entry that is empty, over 32 bytes, or listed twice is refused too, naming the file and key.
`status`, `sniff`, `reset`, `power-cycle`, `fan`, `channels`, `scan`, `sd`, `update-nodes` and `bluetooth` read
only `[device]`, and treat a broken file as no device remembered, so it cannot stop them.
`bluetooth pair` ignores `link`. `update-device` reads only `[device]`, and refuses a broken file,
since it decides which board gets firmware. `flash-nodes` never
reads the file. Settings (`c`) rewrites the whole file on save. It has no row for `[pager]`, and
keeps it as the file has it.
The waiting-for-GPS pop-up's box writes `[gps] wait-for-fix = false` when ticked, and drops the
key when unticked.
`run` writes `[device] mac`, `serial` and `bluetooth-address` when the device it remembers
changes, and `link` once the device answers over it; see "Keyboard commands", "When nothing
arrives" and "The Bluetooth link". `update-device` writes `mac` and `serial` for a device it found
and updated, when no other is remembered; see "Updating the device". When the file is missing,
`run` creates it holding only the three empty `[api-keys]` keys, except under `--sim`. A new file
is readable only by its owner.

A Wi-Fi sighting whose SSID equals an `excluded-ssids` entry is dropped before wartui counts or
records it, so it never reaches the capture, an export, or an upload. An SSID
excluded mid-run is dropped from its next sighting on. Sightings recorded before then stay in the
capture, but `export`, `analyze` and `upload` leave out every sighting of an SSID excluded when they
run. The match is exact and case-sensitive: `homenet` does not exclude `HomeNet`. Bluetooth names
are never matched. `--record-raw` keeps whole frames, so those still hold an excluded network's
bytes.

| OS               | Default path                                                                                                     |
|------------------|------------------------------------------------------------------------------------------------------------------|
| macOS            | `~/Library/Application Support/wartui/wartui.toml`                                                               |
| Linux and others | `$XDG_CONFIG_HOME/wartui/wartui.toml`, or `~/.config/wartui/wartui.toml` when that variable is unset or relative |

wartui keeps what it can rebuild in its state directory: the release images it fetched
(`images/<tag>/`) and the saved databases of the device's GPS receiver (`gps-aid/`, see "Positions").

| OS               | State directory                                                                              |
|------------------|----------------------------------------------------------------------------------------------|
| macOS            | `~/Library/Application Support/wartui/`                                                      |
| Linux and others | `$XDG_STATE_HOME/wartui/`, or `~/.local/state/wartui/` when that variable is unset or relative |

`--config PATH` reads another file, for testing and debugging. Every command that reads the file
takes it: `run`, `export`, `analyze`, `upload`, `status`, `sniff`, `reset`, `power-cycle`, `fan`,
`channels`, `scan`, `sd`, `update-nodes`, `update-device`, `bluetooth` and `gps-cold-start`. A named file that is
missing is refused; a missing default file silently means the built-in defaults.

### Benchmarking the store

The hidden `bench` judges a store change on the card it will run from. It drives the simulator
through the engine into a fresh database, drawing nothing, and reports rows, commit times, and, on
Linux, what the kernel and block device wrote.

```sh
wartui bench --db /path/on/the/card/bench.db --fresh --duration 300 --json
```

`--profile drive` (default) is ten nodes at real time; `burst` is fourteen (`plan::MAX_NODES`), the
most a device takes. Both scan Wi-Fi and Bluetooth, and the simulated device picks the Bluetooth
node as a real one does; the report's `scan` says which mode ran. Every node reports every sweep in the simulated neighborhood, measuring starts
once every node holds its share, and a run counts only if `idle_node_windows` reads 0.
`--interval` (default 60 s) adds a timeline showing when the card slowed. Each SQLite and batching
setting has a flag, so two settings compare on one binary. The store checkpoints on its own thread
after each commit; `--checkpoint-every MS` spaces those out, and `--inline-checkpoint` puts SQLite's
own back in the commit. A benchmark whose capture stops itself on a short disk fails with the reason
and reports no figures. [`docs/store-io-findings.md`](../../docs/store-io-findings.md) has the
method and numbers.

### Probing the device's GPS receiver

The hidden `gps-cold-start` cold-starts the device's receiver, so the next run's first fix starts
from nothing. `--dump` instead polls the receiver's navigation database, prints its frame count
and sizes, then writes it back and counts the receiver's acks. It takes `--device`, `--link` and
`--config`, as `power-cycle` does, and saves nothing.

```sh
wartui gps-cold-start
wartui gps-cold-start --dump
```

The hidden `run --no-gps-aid` neither writes a saved database to the receiver nor saves one, so a
cold start then a run measures the unaided first fix (see "Positions").

### Flashing the nodes

`flash-nodes` puts one node image on every node plugged in over USB, several at once, never on the
device.
It uses `espflash`, which must be on `PATH`.

```sh
wartui flash-nodes --dry-run     # what would be flashed, and from where
wartui flash-nodes
wartui flash-nodes --skip 02:00:5E:10:44:C0
```

| Flag                    | Default        | What it is                                                                 |
|-------------------------|----------------|----------------------------------------------------------------------------|
| `--skip MAC`            | —              | Leave this board alone; repeatable                                         |
| `--image BIN`           | —              | Flash this merged image rather than building or fetching one               |
| `--firmware-dir DIR`    | the checkout's | Build the image from the node firmware here                                |
| `--jobs N`              | `4`            | How many boards to probe or flash at once                                  |
| `--dry-run`             | off            | Probe and report; build, fetch and flash nothing                           |

**No device has to be known.** A USB serial port that could be the device is told apart by its USB
IDs and skipped, so the run reads no `wartui.toml`. Every attached Espressif native-USB ESP32-C5
that isn't named with `--skip` gets node firmware, including any other C5 board on the host.

A board is flashed only when all five hold; otherwise it is skipped and listed with the reason:

1. It is native USB Serial/JTAG (`303a:1001`) and reports its address as its serial number. A
   USB serial port that could be the device is skipped with its own reason, since
   `update-device` updates the device.
2. It is not named with `--skip`.
3. `espflash board-info` reads an ESP32-C5.
4. `espflash board-info` reads the same address from the chip that the OS reported for the port.
5. `espflash board-info` reads at least 4 MB of flash, which the node's two app slots need.

The image is merged (bootloader, `firmware/node/partitions.csv`, app) and written at `0x0` with
`espflash write-bin`. Then `espflash checksum-md5` reads the chip's MD5 of the image's range, less
`otadata`, which the board's bootloader may already have written to. That, not the write's exit
status, decides whether the board was written: some C5 ROM loaders refuse espflash's closing
`FlashEnd` after a long write, although every byte landed, and espflash then exits with an error.
On a match, a second `write-bin` overwrites `otadata` (`0xd000`, `0x2000`) with
erased bytes, so the board boots the app just written whatever slot an earlier over-the-air update
left selected. No espflash call loads the flasher stub, because some C5 boards hang on it until
unplugged, so the write is slower than with it. The image comes from the first source that
applies:

- `--image BIN`, as given.
- `--firmware-dir DIR`, or the checkout's `firmware/node` when this binary was built from one:
  `cargo build --release` there, merged with `espflash save-image`.
- The release this binary was built for: `wartui-node-fw-esp32c5.bin`, checked against its
  `SHA256SUMS` and kept under the state directory (`images/<tag>/`) so an offline host can reflash.

The chip in the image's header must be the C5, or nothing is touched. After flashing, each
node's port is watched for up to 10 s for a line only a boot prints; a node not seen to boot is reset
once more with `espflash reset` and watched again, since espflash's reset does not always take and
the old image runs on until a power cycle. Each board prints a line by its last two octets:

| Line                                                                    | Meaning                                         |
|-------------------------------------------------------------------------|-------------------------------------------------|
| `flashed`                                                               | Written, and seen to boot                       |
| `flashed, but not seen to reboot: power-cycle it to run the new image`  | Written, but the old image may still be running |
| `flashed, but not seen to reboot, and espflash reset failed: …`         | As above, with the reset's full output beneath  |
| `failed: …`                                                             | espflash's last line, full output beneath       |
| `skipped: …`                                                            | Not touched, with the reason                    |

A `failed:` line after a write that espflash reported as done names the checksum instead: the range
checked, and the MD5 it read back or why it read none. A failure or a board not seen to reboot
fails the run; skips do not. `--dry-run` still resets each candidate once, since `board-info` does.

**Plug the boards straight into the host to flash them.** Some USB hubs pass the probe but fail
the write, with `failed: … Timeout while running FlashData command` even one board at a time. A
write that fails partway leaves the board with no bootloader. It then resets every few seconds,
dropping off USB each time, until it is flashed again. A run that lists the ports while it is gone
does not see it, and does not fail for it, so run `flash-nodes` again until the board's line
shows.

### Updating the device

`update-device` updates the device over the link it is reached on: the cable in its DATA port, or
Bluetooth. It picks the link as every command does: `--link`, else USB for a `--device`
path, else `[device] link`, else USB. Bluetooth is slower than USB, and an update that fails over
it is recovered over USB ("Over Bluetooth" below).

```sh
wartui update-device --dry-run                       # which board, and the image's source
wartui update-device
wartui update-device --device 71:F4
wartui update-device --link bluetooth --device 44:C0
```

| Flag                    | Default         | What it is                                                                   |
|-------------------------|-----------------|------------------------------------------------------------------------------|
| `--device PATH\|MAC`    | see below       | The device to update; `71:F4` works too, and a silent path is set up         |
| `--link usb\|bluetooth` | `[device] link` | Which link carries the update; see "Over Bluetooth"                          |
| `--config PATH`         | per-OS path     | Where to read and save the remembered device; see "Config file"              |
| `--image BIN`           | —               | Send this app-only image rather than building or fetching one                |
| `--firmware-dir DIR`    | the checkout's  | Build the image from the device firmware here                                |
| `--dry-run`             | off             | Report the board, a setup and the sources; write nothing. Resets a silent P4 |
| `--yes`, `-y`           | off             | Update without asking. Does not agree to set up a blank P4                   |
| `--force`               | off             | Also send an image the device already runs. Still asks, unless `--yes`       |
| `--first-flash`         | off             | Set up a blank P4 without asking; see "Setting up a main board"              |
| `--loader BIN`          | —               | The merged P4 C6 loader for a blank P4; a rehearsal one stops after the C6   |

**Over USB, the device is chosen first.** Without `--device`, the run asks every USB serial port that
could be a device which one it is, as `wartui ports` asks, and shows `Searching for devices...`
meanwhile. A node beside the device changes nothing.

- **One answers**: the run goes on with it.
- **Several answer**: pick one from the list by its number.

```
these wartui devices are connected:
  1  02:00:5E:10:44:C0  /dev/ttyACM1  3.1.0   remembered
  2  02:00:5E:10:71:F4  /dev/ttyACM0  3.2.0
Which device? [1]
```

The device remembered in `wartui.toml` is 1, and Enter picks it. When it does not answer, the run says
so first, and lists the others with no default. Ending the input (ctrl-d) picks none, and nothing is
updated.

**With `--yes`, or without a terminal, nothing is guessed.** The device is the remembered one, or the
only one that answers when none is remembered.

The run asks only the ports it needs:

| `--device`                                                          | Ports asked                                                                |
|---------------------------------------------------------------------|----------------------------------------------------------------------------|
| Omitted                                                             | Every one that could be the device                                         |
| A path                                                              | That one. None when it is not a USB serial port that could be the device   |
| The remembered device's whole address                               | The port it last answered on; the others only when it does not answer there |
| Omitted with one remembered, under `--yes` or without a terminal    | The same                                                                   |
| The end of an address, or another address                           | Every one that could be the device                                         |

The end of an address asks every port because two devices can share it.

The run is refused when:

- `--device` is a path that is not a USB serial port that could be the device, such as a node's.
  Nothing is opened, and the refusal lists the ports that could be.
- `--device` is an address that matches no device that answered, or several. A node's address is the
  first of these.
- No device answers, and no silent USB serial port is left to set up ("Setting up a main board"). A
  path whose port is silent and is no blank main board is refused for that port alone.
- Under `--yes` or without a terminal, the remembered device does not answer, or a node carries its
  address, whatever else is connected; or several devices answer and none is remembered. Name the
  device with `--device`.

**Then it asks.** Once the image is built or downloaded and the device has answered, the question
names both versions, and only `y` or `yes` sends anything:

```
Update device 44:C0 from 3.1.0 to 3.2.0? [y/N]
```

An image of the version the device runs, but not the same one, reads
`from 3.2.0 to another build of 3.2.0`. A device already on this very image is left alone with no
question, unless `--force` sends it again: `Update device 44:C0 again, to the 3.2.0 image it already
runs?`. `--yes` updates without asking; without a terminal the run is refused unless `--yes` or
`--dry-run` is given. `--first-flash` agrees to a setup alone, so with it and no terminal a blank
board is set up and a device that answers is refused.

A device chosen without `--device` is saved to `wartui.toml` once updated when none is remembered, so
`run` and the next `update-device` find it first. Another remembered device is never replaced. With
`remember device` off, nothing is saved, nor is a device named with `--device`. When the save fails,
the update still succeeds and a line says why.

A blank main board is set up by the same command; see "Setting up a main board".

The image comes from the same three sources as `flash-nodes`'s, with `firmware/p4-bridge` for
`firmware/node`; a release publishes one under the same
`images/<tag>/`. Nothing is sent unless the image is an app-only image whose header names the
`esp32p4` and whose descriptor names `wartui-p4-bridge-fw`, its checksum and appended SHA-256 hold,
and it fits the P4's app slot of 0x7F0000 bytes, about 7.9 MiB.

The run opens the device, checks it answers as a P4 with the chosen address, asks, and sends the
image. The P4 checks it, switches slots and reboots into it on trial. The connection holds through
the reboot, and the run asks the P4 to announce itself every second, since a rebooted P4 says
nothing until it hears a host. It waits up to 120 s for the P4 to come back, and the first frame
after the C6 answers confirms the image. Each announcement names the image the P4 runs and whether
it is still on trial, and the run reads the outcome from them. A fault the device repeats with its
announcement is printed once. Its GPS receiver's faults and its other log lines are not printed,
since they say nothing of the update; `--log-file` keeps them. When the new image carries a new C6
image, the P4 then updates its C6, and the run prints that progress for up to 30 s. A P4 already
running the image is left alone, unless `--force`. A forced run cannot tell a rollback from an
install, since both leave the P4 on the same image.

**A device on another major, or another build of this one, is updated all the same.** Every other
command refuses it ("Another major or build" below), and `update-device` is the fix: its update
travels in the part of the link every build shares, so it first prints what it found, `runs other
firmware, device firmware 1.0.0, newer than wartui 0.1.0, which this wartui only updates or resets`,
then asks and updates as above. An image that brings the device onto another major is judged the
same way; the C6's progress is not printed for it, since this build does not read that device's
lines. When the device already runs the image being sent, the run fails instead, with `already runs
this image`: sending it again changes nothing, and the remedy is a wartui built from the tree the
image came from, or another image. `--force` sends it all the same.

A ctrl-c before the image is sent ends the run with nothing updated. One while it is sent stops the
run: it ends the update on the P4, which keeps its image, prints `stopped before the install; …
keeps its image`, and exits 130, as an interrupted command does. Once `installing` is printed the
run goes on to the outcome, since only a host confirms the new image; a second ctrl-c exits at once.
The board prints, by its last two octets:

| Line                                                     | Meaning                                                |
|----------------------------------------------------------|--------------------------------------------------------|
| `n%  sending`                                            | The image is on its way                                |
| `installing; waiting for the device to come back`        | The P4 holds the whole image and is rebooting into it  |
| `installed and confirmed`                                | The P4 came back on the new image and confirmed it     |
| `fault  …`                                               | A fault the device sent, other than its GPS receiver's |
| `Info  …`                                                | Its C6's update progress, or `last boot panicked: …`   |
| `already runs this image (use --force to send it again)` | Nothing was sent                                       |
| `stopping; ending the device's update session`           | A ctrl-c while sending; the run ends                   |
| `installing, so the update runs to its outcome; …`       | A ctrl-c after the install; a second one exits         |

The P4 stops its scan as it takes the image, over either link. A run that fails leaves the scan
stopped: `wartui run` or `wartui scan start` starts it again.

The run fails, and the P4 keeps the image it ran, when:

- The P4 came back on its old image: the new one did not boot, and its trial watchdog rolled it
  back on its third boot.
- The link dropped mid-transfer, the P4 restarted into another image, or the P4 could not
  switch to the image it received. Run `update-device` again. A restart of the C6 alone does not
  stop the transfer.
- The P4 does not announce itself within 10 s: another program, such as a running `wartui run`,
  holds the port, or the device is still starting. Try again.
- The P4 sends frames this build cannot read, or names no image and does not answer the update:
  the run says `the device runs other firmware, too old to take an update over its link`. Flash it
  once by hand ("Building or recovering a device").
- The P4 refuses the update: it has no second app slot, as on espflash's default partition table.
  Flash it once by hand with its own table ("Building or recovering a device").
- The device's port stops taking the image: the run says at what percent, then that the port has
  not closed. If the command does not return, unplug and replug the device's DATA cable.
  `update-device --link bluetooth` carries the update. A Mac does this behind a dock's chained
  hubs, and not from its own port or through one USB 2.0 hub
  (`docs/p4-host-uart-findings.md` § "A Mac host behind a dock's hub chain").

The run also fails when the P4 came back on the new image and still announces it on trial 3 s
later, or announces that confirming it failed (`could not confirm it`, after the P4's own line
saying why). The image then rolls back unless a host confirms it: run `update-device` again, or any
`wartui` command that opens the device.

#### Over Bluetooth

The device is the one `--device` names, by address, or the one remembered over Bluetooth in
`wartui.toml`; never one a scan merely hears. Nothing is probed or listed, and nothing is saved.
With neither, the run is refused and asks for `--device XX:YY`. With `link = "bluetooth"` saved,
pass `--link usb` to pick among the devices plugged in. The question is the same. Once it is
answered, the run stops the device's scan before it sends, saying so when the device does not report
it stopped; the P4 boots stopped either way. Toward a device on another major or build it sends no
stop: the P4 stops its own scan when it takes the update.

The P4's reboot resets its C6, which drops the link, and when the new image carries a new C6 image
the C6's update drops it again. The transport reconnects each time, and the run reads the outcome
across the reconnects: it waits up to 180 s for the device to come back, then up to 150 s more, long
enough for three trial boots to end in a rollback. It asks the device to announce itself as soon as
the link comes back, and every second after. It ends once an announcement says the new image is
confirmed and the link has stayed up 5 s with no restart and no line about the C6's update. An update takes about 80 s over
Bluetooth, against about 20 s over USB, from a PC at a 30 ms connection interval. Besides the lines
above, the board prints:

| Line                                                        | Meaning                                                       |
|-------------------------------------------------------------|---------------------------------------------------------------|
| `the link dropped as the device restarts; reconnecting`     | The P4 is rebooting into the image, or its C6 is restarting   |
| `the radio restarted on its bundled image`                  | The C6's update ended and the link came back                  |
| `did not report its scan stopped; updating anyway`          | The device did not answer the stop in 2 s                     |

It fails, beside the cases above, when:

- The link drops while the image is sent. The device keeps its image; run `update-device` again.
- The device comes back on the life it had before the install: `never took the install, and keeps
  its image`. The link dropped before the P4 took the `Install`. Run `update-device` again. A C6
  that restarts alone at that moment reads as a rollback instead.
- The device does not come back within 180 s, or comes back on the new image still on trial at
  the end: `no confirm was seen over Bluetooth`, and the image rolls back unless a host confirms
  it.
- Nothing answers over Bluetooth: the same notice `status` gives ("When the Bluetooth link does not
  come up").

A failed update over Bluetooth is recovered over USB: run `update-device --link usb`. Nothing resumes
a partly sent image.

### Updating over the air

`update-nodes` updates the nodes' firmware through the device, with no USB cable to them. It reaches the
device over the link every command picks ("The Bluetooth link"); over Bluetooth it is slower than
over USB, and a link that drops fails each node's update as a pulled cable does. Over USB without
`--device` it picks the device as `update-device` does, list and all ("Updating the device"), and never
saves it. Over Bluetooth the device is the one `--device` names or the one remembered over Bluetooth in
`wartui.toml`, never one a scan merely hears; with neither, the run is refused and asks for
`--device XX:YY`. It listens for heartbeats, shows what it would do with each node, asks, then updates
every chosen node at once while it uploads the image into the device's node image cache. Nothing else
may hold the device meanwhile, so stop `run` first.

It listens for up to 12 s (`--listen`), and goes on as soon as every node the device counts, or every
`--node`, has been heard. A silent node takes the whole time. So does a device switched on less than
6 s ago, until it has been up that long, since its nodes are still starting.

```sh
wartui update-nodes                                    # every node heard
wartui update-nodes --node N3 --node N7                # just these two
wartui update-nodes --image wartui-node-app-esp32c5.bin --yes
```

| Flag                    | Default          | What it is                                                    |
|-------------------------|------------------|---------------------------------------------------------------|
| `--device PATH\|MAC`    | asked for        | The device, by path, address or `00:08`                       |
| `--link usb\|bluetooth` | `[device] link`  | How to reach it; see "The Bluetooth link"                     |
| `--node SLOT`           | every node heard | A node to update, by the name its node block shows (`N3`)     |
| `--image BIN`           | —                | Send this app-only image, to the nodes of the board it is for |
| `--firmware-dir DIR`    | the checkout's   | Build the image from the node firmware here                   |
| `--listen SECS`         | `12`             | The longest to gather heartbeats before choosing              |
| `--force`               | off              | Also update a node on the image's version, or a newer one     |
| `--yes`, `-y`           | off              | Update without asking                                         |
| `--sim N`               | —                | Update fake nodes, running an older version, instead          |
| `--config PATH`         | per-OS path      | Where to read the remembered device; see "Config file"        |

**The image is app-only**: what one app slot holds, not the merged image `flash-nodes` writes.
Its board and version come from the app descriptor inside it, never from its file name. A merged
image, one built for no node board, or one over 1920 KiB is refused. So is a corrupt one: its
segment checksum and appended SHA-256 are checked as the bootloader checks them, before anything
is sent. Each board gets its own image, from the first source that applies:

- `--image BIN`, sent only to nodes of the board its descriptor names.
- `--firmware-dir DIR`, or the checkout's `firmware/node` when this binary was built from one:
  `cargo build --release`, saved with `espflash save-image` without `--merge`.
- The release this binary was built for: `wartui-node-app-esp32c5.bin`, checked against its
  `SHA256SUMS` and kept under `images/<tag>/` like `flash-nodes`'s.

**The table comes first.** Each node heard, or each one `--node` names, gets a line, in slot order:

```
node     board      version   image     action
N3       esp32c5    0.1.0     0.1.1     update
N7       esp32c5    0.1.1     0.1.1     skip: already 0.1.1
```

A `--node` slot no node heartbeated from during the listen is refused, and so is any `--node` on a
device with no node slots. The progress lines name nodes the same
way.

| Action                            | Why                                                                       |
|-----------------------------------|---------------------------------------------------------------------------|
| `update`                          | The image is newer than what the node runs, or `--force`                  |
| `confirm`                         | The node runs the image's version on trial; it is confirmed, not resent   |
| `skip: already 0.1.1`             | The node runs the image's version                                         |
| `skip: older image (use --force)` | The node runs a newer version than the image                              |
| `refuse: no image for <board>`    | `--image` is for another board, or no node firmware is built for this one |

Only the heartbeat's version, board and flags are read, so a node `run` shows as `needs update` is
one `update-nodes` reaches. `update-nodes` and `flash-nodes` update only an ESP32-C5: `update-nodes` refuses any other board,
and `flash-nodes` skips it. Without `--yes`, `update-nodes` asks once before sending anything:
`Update 10 nodes on device 44:C0? [y/N]`.

**The image goes to the device once**, however many nodes take it, and the `cache` line says how
long that took. It goes beside each node's update request, and no node gets a byte of it before
the device has checked its SHA-256.

**Each node then gets a progress line**: how much of the image it holds, the rate, and the phase
(`waiting for the node`, `sending`, `verifying`, `rebooting`, `confirming`). On a terminal the lines
are redrawn in place; otherwise each node gets a line at each phase change. Each ends `done 0.1.1
(confirmed)`, `failed:` with the reason, or `on 0.1.1, but its radio is off; restart the device`.
That last node runs the new image and keeps it, but scans nothing (["Reading the node
blocks"](#reading-the-node-blocks)). It makes the run exit non-zero, as a failure does. A node that
fails leaves the others updating, and keeps its old image. A node that reboots mid-transfer is
picked up again on its next heartbeat, and the image starts over from the beginning. Any failure
makes the run exit non-zero, and ctrl-c aborts every node still updating and stops. So does a device
that loses the image mid-run, by rebooting or by not hearing the host for 15 s. With `--log-file`
and `RUST_LOG=wartui_core=debug`, the log holds every frame sent, every send result, every status
from a node and every phase change, as `key=value` fields.

**How long it takes.** The upload to the device is bounded by its link, about 386 KB/s over
USB, so it takes a few seconds. Over Bluetooth it runs at about 17 KB/s from a PC at a 30 ms
connection interval, so an update of ten nodes takes about a minute and a half in all.
`update-nodes` stops the device's scan before it sends anything, so the nodes idle through the update and
stay idle afterwards until a `run` or `wartui scan start` starts it again. Each node's first frame
goes at once to the slot the listen heard it in, and one that has moved since waits for its next
heartbeat, a second away on an idle node. Then every node streams at once, the two buses side by
side. A node waits to write each 4 KB sector, and at each 64 KB block to erase the block first: a
fraction of a second when the slot holds an old image, during which it takes nothing over the bus.
The reboot and confirmation add a few seconds more. A node's first update after a USB flash writes
into a blank slot, so its erases cost less ([`docs/ota-findings.md`](../../docs/ota-findings.md)).

**Each node then recalibrates its receiver.** The nodes reboot into the image together, and nodes
that start together can miss weak networks. So the device has each recalibrate about three seconds
after the last one starts, one at a time, as after any start. That takes about 12 seconds with 14
nodes, and `update-nodes` does not wait for it.

**Trial, confirmation and rollback.** A verified image is switched to at once, and the node
reboots into it on trial: `update-nodes`'s plan table shows `;trial` after its version. The first record
it hears from the device confirms it, and `update-nodes` sends one, so `done` means the node heartbeated the
new version with the trial over. A node that boots the new image three times without hearing the
device goes back to the old one by itself. A node with no USB cable is never left without a working
image.

A node still on trial is updated like any other: the update's first frame confirms the image it
runs, and the new one goes into its other slot. One on trial on the image's own version, as an
update whose confirmation went unheard leaves it, is only confirmed (`confirm`).

| Failure                                       | What to do                                                                       |
|-----------------------------------------------|----------------------------------------------------------------------------------|
| `the device did not take the node image (…)`  | That board's nodes were not updated. `no PSRAM`: PSRAM did not map; else rerun   |
| `the device lost the node image; …`           | Run again: nodes it confirmed keep the new image, and the rest start over        |
| `no answer to the update request in 30 s`     | Check `wartui sniff` hears it, and run again; persisting, `flash-nodes` it       |
| `the node refused the update: …`              | Its partition table has no `trial` sector, or its flash failed: `flash-nodes` it |
| `the image is larger than the node's …`       | Build a smaller image; the slot holds 1920 KiB                                   |
| `the node could not write its flash`          | Run again; if it repeats, `flash-nodes` it                                       |
| `the image arrived corrupted …`               | Run again                                                                        |
| `node not answering`                          | It kept dropping the update; move it nearer the device, check its power, rerun   |
| `the node could not switch to the new image`  | `flash-nodes` it                                                                 |
| `no heartbeat from the new image within 60 s` | Power-cycle it; after three boots unconfirmed it returns to the old image        |
| `still running …`, `rolled back to …`         | The new image did not run on that node, which is back on the old one             |
| `the new image was never confirmed; …`        | It returns to the old image after three boots; a started scan confirms it        |
| `on 0.1.1, but its radio is off; …`           | The update is on the node. Restart the device, and see if `run` shows it `alive` |

### Power-cycling a node

The device switches each node's power, so a hung node comes back without anyone reaching for
it. `p` on a node's block asks first, then switches that node off for a
second and on again. From the shell:

```sh
wartui power-cycle --slot N3              # the name its node block shows
wartui power-cycle --slot N3 --device 44:C0
```

It resolves one device as `wartui reset` does, and takes `--config PATH` as `status` does. `--slot`
takes the slot labels, `N1` to `N10` or `N14`; another name is refused with the range
(`"N12" is not a slot on this 10-node device: name one of N1 to N10`). A device with no node slots
is refused before anything is sent. A node with its own USB plugged in stays powered through a cycle.
When the device takes the node supply to be lost, or to have dipped, it switches every node off and
powers them again one after another ([`docs/node-bus.md`](../../docs/node-bus.md#on-the-carrier-board)).
Each then recalibrates its receiver, as after any start. Otherwise nothing power-cycles a node on
its own. Once the supply has been lost or has dipped, `wartui status` prints a `supply` line after `fan`:
`supply     lost 2×, last 1h 3m ago, for 2.1 s`, or `out now` in place of how long it lasted while
no node has answered. The supply is back once a node answers. A loss from before the radio last
restarted has no time on the radio's clock, so the line says `last before radio restart` instead.

The device answers once the node is powered again, or says why not:

- `N3 power-cycled`: done.
- `this device has no node slots, so it cannot switch node power`: the device found no node
  slots at boot.
- `N3 was not power-cycled: the device's node power switch did not answer`: the device could not
  reach the switch. One that fails at boot is a `fault` in `wartui status` too.

### The lid fan

The device has a header for a 4-pin PWM fan, a Noctua NF-A6x15 5V PWM. The device keeps its duty,
0 to 100 %, in its own flash and boots into it, so the duty holds across its reboots and with no
host attached; `wartui.toml` holds none. A device with nothing stored runs the fan at 100 %, as it
does while it resets. The fan stops at low duty: on the bench it needed 15 % to start from rest,
kept turning down to 10 % once spinning, and stopped at 5 % and 0 %.

```sh
wartui fan                  # the duty and speed now
wartui fan 40               # set 40 %, wait 2 s, then print the duty and the speed at it
wartui fan 40 --device 44:C0
```

It resolves one device and takes `--config PATH` as `power-cycle` does. A device with no node
slots has no fan and is refused. The device writes a duty only when it differs from the one it
stored. One it could not save holds until its next reboot, and `wartui fan` prints the device's
`fault` line saying so. Setting the same duty again retries the save.

In `run`, settings' `fan` row shows the duty the device last reported and steps it by 5 %. `Enter`
sends it only when the row moved; `no fan` means the device reported none, and `no device` that the
link is down. While the link is up, the header shows the fan after the device, as
`fan 40% 1830 rpm`, or `fan 40%` with no reading: in the device's first second, and for a second or
two after a duty change, since no reading spans two duties. `wartui status` prints a `fan` line too.

After it, `wartui status` prints the chips the fan cools: `die temp   main 48 °C · radio 45 °C`, and
`radio rail 3.30 V · heap 64K used 40K free 104K peak`, the C6's 3.3 V rail and its heap in KiB.
The radio reports both every 10 s once its Bluetooth controller is up, and reads
`not reported yet` before that; `—` is a failed reading. A die runs well above the air around it.
Every chip's reading applies its eFuse calibration, as ESP-IDF's driver does: the radio's and each
node's as well as the P4's. Calibrated, the bench radio's reading matched an IR thermometer's, and
the P4's sat within about 3 °C of it (`docs/p4-sd-findings.md` § "The P4's die temperature").

### The SD card

The device's board has a microSD slot. `wartui sd` shows the card, and `wartui sd format` formats
it: one FAT32 partition labeled `WARTUI`, laid out as a new card ships. **A format erases
everything on the card**, and the command asks no confirmation, as `power-cycle` does not.
`wartui sd log` reads or sets the SD log setting: whether the device logs to the card.
`wartui sd speed` reads or sets the card's bus clock.

```sh
wartui sd                   # the card now; changes nothing
wartui sd format            # erase and format it, then print the card
wartui sd format --device 44:C0
wartui sd log               # the log setting, and what the log is doing
wartui sd log off           # stop logging; `on` starts again
wartui sd speed             # the bus clock
wartui sd speed 20          # clock the card at 20 MHz; `8` is the default
```

```
$ wartui sd format
formatting the SD card on device 02:00:5E:10:9D:24
SD card formatted
sd card    58.9 of 58.9 GB free
```

The card line reads:

| Line                                 | What it means                                          |
|--------------------------------------|--------------------------------------------------------|
| `53.7 of 58.9 GB free`               | A FAT32 volume, and its free space                     |
| `58.9 GB, FAT32`                     | A FAT32 volume whose free space the device cannot read |
| `58.9 GB, not FAT32`                 | A card to format before the device can use it          |
| `formatting`                         | A format is running                                    |
| `card error (58.9 GB)`               | The card failed a read or the last format              |
| `no card`                            | The slot is empty                                      |
| `no slot`                            | The device drives no card slot                         |

GB here is MiB / 1024. It resolves one device and takes `--config PATH` as `scan` does, and `--sim`
as `status` does. A format of a 64 GB card takes a few seconds. The command waits up to 120 s for
the device's answer and fails with its words unless the card was formatted:
`no SD card to format`, `the SD card is already being formatted` or `the SD card format failed`.
`wartui status` prints an `sd card` line too.

`wartui sd log on` and `wartui sd log off` set the setting alone, which the device keeps across its
reboots; with none stored, it logs. The command reads the setting back and fails with
`the device did not take the setting` when the device holds the other one. With no state given, it
prints the line and changes nothing:

```
$ wartui sd log
sd log     on · writing LOG/00000007.BIN · 1.2 MB written · 0 dropped · 0 errors · longest step 90 µs
```

The log line reads:

| Line                                | What it means                                                                                                        |
|-------------------------------------|----------------------------------------------------------------------------------------------------------------------|
| `on · writing LOG/00000007.BIN · …` | Logging to that file; bytes written, records dropped, card errors, and the writer's longest stretch without yielding |
| `on · waiting for a card`           | On, with no card the device can write to yet                                                                         |
| `on · card full`                    | No room above the reserve, which deleting the old logs cannot restore; every log is kept                             |
| `on · volume refused`               | The card's volume is one the device will not write to; format it                                                     |
| `on · stopped after a card error`   | Stopped until the card is reinserted or formatted, or the setting is turned off and on                               |
| `off`                               | The setting is off                                                                                                   |
| `no slot`                           | The device drives no card slot                                                                                       |

`wartui status` prints an `sd log` line after `sd card`.

`wartui sd speed 8` and `wartui sd speed 20` set the card's bus clock in MHz, which the device keeps
across its reboots; with none stored, it clocks the card at 8 MHz. A change applies at once: the
device ends the log's file, identifies the card again at the new clock, and logs on in a new file;
during a format, once it ends. The line shows the setting, not the clock the card runs at: a card
that does not answer at the new clock reads `no card` on the `sd card` line. Pick 20 MHz for a card
that runs clean at it, as the bench card does (`docs/p4-sd-findings.md`); keep 8 MHz for a card that
counts `errors` on the `sd log` line at 20. The command reads the setting back and fails with
`the device did not take the setting` when the device holds the other one. With no speed given, it
prints the line and changes nothing:

```
$ wartui sd speed
sd speed   8 MHz
```

`wartui status` prints an `sd speed` line after `sd log`, or `no slot` for a device with no card
slot.

In `run`, settings' `debug log` and `speed` rows, under `sd card`, set the log and the clock as
`wartui sd log` and `wartui sd speed` do; see "In settings (`c`)". The `format` row below them
shows the card as the device reports it, and changes while settings is open. `Enter` on it opens a confirm naming the card's size; `y` sends the
format, and any other key cancels. Settings stays open behind the confirm, its edits kept. The
footer says `formatting the SD card…`, then the device's answer when it comes. The row reads:

| Row                    | `Enter`                                     |
|------------------------|---------------------------------------------|
| `53.7 of 58.9 GB free` | Asks to format                              |
| `58.9 GB, not FAT32`   | Asks to format                              |
| `card error`           | Asks to format                              |
| `formatting…`          | Nothing: a format is running                |
| `no card`              | Nothing: the slot is empty                  |
| `no slot`              | Nothing: the device drives no card slot     |
| `waiting`              | Nothing: no status from the device yet      |
| `no device`            | Nothing: the link is down                   |

#### The log's files

`wartui sd files` lists the log's files on the card, `pull` saves copies of them, and `delete`
deletes them, over the link, with the card left in its slot. Each works with the log on or off.

```sh
wartui sd files                          # every file, its size, and the one the log writes
wartui sd files pull --all --to logs     # a copy of each, as logs/NNNNNNNN.BIN
wartui sd files pull 6 7                 # two files, into the current directory
wartui sd files delete 6                 # one file; `--all` deletes every file
```

```
$ wartui sd files
LOG/00000006.BIN    1.0 MB
LOG/00000007.BIN    1.2 MB  open
2 files, 2.2 MB
```

A `FILE` is a number (`7`) or a name (`00000007.BIN`, `LOG/00000007.BIN`). `open` marks the file
the log writes. A number not on the card stops the command before it pulls or deletes anything:
`not on the card: LOG/00000009.BIN`. A card with no volume stops it with its card line, such as
`sd card    58.9 GB, not FAT32`.

`pull` saves each file's exact bytes as `DIR/NNNNNNNN.BIN`, so `wartui sd-log DIR` reads them as it
reads the card. `--to DIR` is the current directory unless given, and is created if missing. The
open file is pulled up to its size in the listing, as the log goes on writing. A copy that already
exists is refused before anything is pulled; `--force` fetches it again from the start. Each file
is written as `NNNNNNNN.BIN.part` and renamed once whole, so a pull cut short leaves only the
`.part`, which the next pull overwrites. On a terminal a line shows each file's progress, as
`LOG/00000007.BIN  0.6 of 1.2 MB  50%  380 KB/s`; otherwise a line per file says how it went:

```
$ wartui sd files pull --all --to logs
LOG/00000006.BIN  1.0 MB in 2.7 s, 380 KB/s
LOG/00000007.BIN  1.2 MB in 3.2 s, 384 KB/s
pulled 2 of 2 files to logs
```

A pull over Bluetooth is much slower than over USB: 8 to 113 KB/s measured on Linux and
22 to 86 KB/s on a Mac, against about 380 KB/s at most over USB.

`delete` asks no confirmation, as `sd format` does not. It deletes in number order, the open file
last, a line each, then prints the card line. Deleting the open file is allowed: the device closes
it and logs on in a new file.

```
$ wartui sd files delete 6
deleted LOG/00000006.BIN
sd card    53.7 of 58.9 GB free
```

A file the device could not send or delete, such as one deleted while it was pulled, gets a line
saying why; the rest go on, and the command fails at the end. Numbering restarts past the highest
file left on the card, so after deleting every file, pull into a fresh folder. With the log on,
`delete --all` leaves the new file the log opens; turn the log off first for an empty `LOG/`. The
commands resolve one device and take `--config PATH` as `wartui sd` does.

### Reading the SD log

`wartui sd-log` prints the device's log as text. It reads the log files off the card, mounted or
copied, and needs no device; `wartui sd log` is the setting, and `wartui sd files pull` copies the
files over the link (see "The log's files"). Each path is a file, or a directory such as the card's
`LOG/`, whose `NNNNNNNN.BIN` files it reads in number order.

```sh
wartui sd-log /Volumes/WARTUI/LOG          # every file on the card, in number order
wartui sd-log LOG/00000007.BIN --verbose   # one file, each frame in full under its line
wartui sd files pull --all --to logs && wartui sd-log logs   # every file, over the link
```

```
$ wartui sd-log LOG/00000007.BIN
LOG/00000007.BIN  file 7, part 0 · fw 0.1.0 on ota_0, confirmed · reset PowerOn, last phase Unknown
00:00:05.000  open        format 1 · card 29.7 GB, 29.3 GB free · image abababab
00:00:05.010  ready       02:00:5E:10:44:C0 firmware 0.1.0 link v2
00:00:05.020  status      1200 received, 3 dropped, 0 oversize, up 5s · P4 —
00:00:06.000  status*     1200 received, 3 dropped, 0 oversize, up 6s · P4 48 °C · C6 45 °C 3.30 V heap 40K free
00:00:06.100  log         sd: hello
--:--:--.---  unreadable  20 bytes (CRC mismatch)
00:00:06.120  power       N8 power-cycled
00:00:06.130  heartbeat   N8 57:84 #412 e7 power_on 0.7.0;5g · 3.30 V · 52 °C · refused 3/0 · heap 61K used 39K free 68K peak
00:00:06.140  panic       N8 last boot: src/bus.rs:9:5: oops
00:00:06.200  phone →     WD:START\n
00:00:06.300  phone ←     answer WD:OK
00:00:06.400  owner       Usb → Phone on PhoneSubscribed
00:00:07.000  dropped     3 records lost
00:00:08.000  closed      full, the next file takes over
14 records · 1 unreadable · 3 dropped · 00:00:05.000 to 00:00:08.000
```

The longer lines wrap on a narrow terminal. A header opens each file: its number, which of the boot's files it is, the firmware, the slot it
booted from and whether it is on trial, and why the device booted. It ends `panicked last boot`
when the boot before ended in a panic, and `--verbose` prints the panic's text under it. Every
file of that boot repeats it, so count panics by boot (part 0), not by file. The device also logs
the text at boot as `last boot panicked: …` lines, and says them to the first host that attaches.
A line per record follows: the P4's uptime, with `Nd ` ahead past a day, the record's kind and
what it says. A frame reads as `wartui sniff` prints it. A `ready` from a device on another major
names only its address and version, since the rest of its `Ready` is not read.

| Kind                              | Record                                                                                                  |
|-----------------------------------|---------------------------------------------------------------------------------------------------------|
| `open`                            | The file's first: its format, the card, its free space, the image digest                                |
| `ready`, `status`, `log`, `error` | A frame the device sent; `fleet`, `update`, `cache`, `power`, `sd` too                                  |
| `heartbeat`                       | A node's heartbeat, as the device forwarded it; see below                                               |
| `panic`                           | The text of a node's last panic, sent once after the reset it caused                                    |
| `node`                            | A node's record on another build's layout: its type and length                                          |
| `status*`                         | A status the log built itself                                                                           |
| `phone →`                         | A command a phone wrote                                                                                 |
| `phone ←`                         | A line the device sent a phone, an `answer` or a `stream` line                                          |
| `owner`                           | Who holds the host queue, before and after, and what moved it                                           |
| `dropped`                         | Records the log lost                                                                                    |
| `closed`                          | The file's end: logging turned off, the SD speed changed, a host deleted it, or the next file took over |
| `unreadable`                      | A record that did not decode, its length and why                                                        |

A `status` line ends with the device's own chips: the P4's die, then the C6's die, rail and free
heap once the C6 has reported. A `heartbeat` line names the node by slot and address tail, then:

| Field                             | What it is                                                               |
|-----------------------------------|--------------------------------------------------------------------------|
| `#412`                            | The heartbeat counter, from the node's boot                              |
| `e7`                              | The assignment epoch it holds, `e0` for none                             |
| `power_on`                        | Why the node booted                                                      |
| `0.7.0;5g`                        | Its firmware, `;5g` for a 5 GHz radio, `;trial` for an unconfirmed image, `;radio-off` for a radio that is off |
| `3.30 V`, `52 °C`                 | Its 3.3 V rail and die, `—` for a failed reading or a radio that is off  |
| `refused 3/0`                     | Wi-Fi and Bluetooth sightings a full buffer turned away since boot       |
| `heap 61K used 39K free 68K peak` | Its heap in KiB: in use, free, and the most in use since boot            |

`--verbose` prints a node's heartbeat and panic decoded under their lines, the node's bus counters
included.

An unreadable record costs that record alone: reading goes on at the next one. A summary closes
each file: records, unreadable, dropped and the uptime span. Given several files, it prints a total
too, whose time adds each file's span, since files from different boots share no clock. A file
holding nothing reads `no records`. A path that does not exist, or a directory with no log files,
is the command's error.

### Setting the channels

The device keeps its channels, `all`, `us` or `eu`, in its own flash and boots into them, so they
hold across its reboots and with no host attached; `wartui.toml` holds none. A device with nothing
stored holds `all`. "Choosing channels" has what each covers.

```sh
wartui channels             # the channels the device holds
wartui channels eu          # set EU, then print the channels the device reports
wartui channels us --device 44:C0
```

It resolves one device and takes `--config PATH` as `fan` does. The device writes the channels
only when they differ from the ones it stored. A setting it could not save holds until its next
reboot, and `wartui channels` prints the device's `fault` line saying so. Setting the same channels
again retries the save.

In `run`, settings' `channels` row shows the channels the device last reported. `Enter` sends them
only when the row moved; `no device` means the link is down or no status has reported them yet, so
there is nothing to send them to. The header shows them once the device has reported them, and
`wartui status` and `wartui scan` print a `channels` line too, with a `planner` line under it
(`planner    weighted, sparse nodes auto`). The strip's chart draws only those channels.

The device picks the node that scans Bluetooth; see "Bluetooth".

### The scan

The device plans the nodes' channels and scans with no host attached, so it can be set scanning
for a drive with nothing on the other end of its cable. It boots stopped, keeps no mode across a reboot,
and scans until told to stop. Wi-Fi is the scan, and `--bluetooth` adds Bluetooth to it; the device
picks the node ("Bluetooth").

```sh
wartui scan                     # mode, Bluetooth node, channels, planner, shares; changes nothing
wartui scan start               # scan Wi-Fi
wartui scan start --bluetooth   # scan Wi-Fi, and give one node Bluetooth once two can scan
wartui scan stop                # idle every node
wartui scan start --device 44:C0
```

```
$ wartui scan start --bluetooth
starting the wifi and bluetooth scan on device 02:00:5E:10:9D:24
scan       wifi + bluetooth
bluetooth  N3
planner    weighted, sparse nodes auto
share      N1   21 channels  1,3,5,7,9,11,13,40,48,56,64,104,112,120,128,136,144,153,161,169,177
share      N2   20 channels  2,4,6,8,10,12,36,44,52,60,100,108,116,124,132,140,149,157,165,173
share      N3   bluetooth
```

It resolves one device and takes `--config PATH` as `channels` does, and `--sim` as `status` does. Each
action waits up to 5 s for the device to report the change and fails if it does not. `start` then
reads the device's reports for 3 s, so nodes joining on their next heartbeat are in the plan it
prints. A device switched on less than 6 s ago has nodes still starting, so it reads until then.
The plan comes under a `planner` line naming the deal that cut it. With one node that can scan,
`bluetooth` reads `none yet: it needs two nodes that can scan, and a lone node stays on wifi`; the
device gives Bluetooth to a node once a second joins.

`run` holds the device's port, so `wartui scan` reaches a device only while no `run` is attached.
In `run`, the scan starts on connecting, once a GPS receiver holds a fix (§ "How channels are
assigned"), in the scan type picked as the run started, and quitting stops it. The type holds
until the run ends: to change it, quit and start again.

## Keyboard commands

| Key                    | What it does                                                                 |
|------------------------|------------------------------------------------------------------------------|
| `↑` `↓` / `k` `j`      | Move the cursor by a row of node blocks                                      |
| `←` `→` / `h` `l`      | Move the cursor by one block                                                 |
| `c`                    | Open config (settings)                                                       |
| `g`                    | Show GPS diagnostics: fix and satellites                                     |
| `p`                    | Power-cycle the selected node, after asking                                  |
| `q` / `Esc` / `ctrl-c` | Quit: stop the device's scan and commit the last batch                       |

### Picking the scan

| Key                    | What it does                                                     |
|------------------------|------------------------------------------------------------------|
| `↑` `↓` / `k` `j`      | Move between `wifi` and `wifi + bt`                              |
| `Enter`                | Start the capture in the scan type under the cursor              |
| `q` / `Esc` / `ctrl-c` | Quit before anything starts: no capture is made                  |

The scan pop-up comes up at launch, before the device is connected and before the capture file
exists, unless `--scan` names the type. The cursor starts on `wifi`, and the choice is not saved.
Every other key does nothing, a paste included. Once a type is picked, the run connects, and the
waiting-for-GPS pop-up follows if the run waits for a fix. `--sim` asks too.

### While waiting for GPS

| Key                    | What it does                                                     |
|------------------------|------------------------------------------------------------------|
| `Space`                | Tick or untick `skip this wait at every launch`; saved at once   |
| `Enter`                | Start this run's scan without a fix                              |
| `g`                    | Show GPS diagnostics: fix and satellites, as on the main screen  |
| `q` / `Esc` / `ctrl-c` | Quit: stop the device's scan and commit the last batch           |

The waiting-for-GPS pop-up is up from launch until a receiver has held a fix for 2 s, or `Enter`;
see "Positions". Keys other than those above do nothing. `g` opens the GPS modal over it, which
takes every key until `Esc`, `q` or `g` closes it; the pop-up is then back if the run still waits.
`Esc` quits from the pop-up, as on the main screen, since there is nothing behind it to back out
to. The box is the file's `[gps] wait-for-fix`: ticked, later launches skip the wait. `wait for
gps` in settings turns it back on.

Only `c`, `p`, the waiting-for-GPS pop-up's `Enter` and opening or closing `g` reach the engine,
and no key sets channels; the device authors every share. The scan pop-up's pick reaches no
engine: none runs yet, and the pick is what the capture starts in.

`p` asks before it power-cycles the selected node, and works on a node that has stopped
heartbeating or never has. A device with no node slots refuses it, and so does
a device that is not connected, even with the confirm already open. The device's answer replaces the
key help for a few seconds; see "Power-cycling a node".

### In settings (`c`)

| Key                 | What it does                                                                                                                                   |
|---------------------|------------------------------------------------------------------------------------------------------------------------------------------------|
| `↑` `↓` / `k` `j`   | Move between rows                                                                                                                              |
| `←` `→` / `h` `l`   | Change the selected row; the channels, scan plan and sd speed wrap, the fan, sparse nodes and gps update rate stop at their ends               |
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

The rows are `channels` (`all → eu → us`; see "Setting the channels"), the `scan plan`
(`even`, `weighted`; see "Choosing channels"), `sparse nodes` (`auto`, 1 to 4; the count `weighted` asks
for), the `fan` (0 to 100 %, by 5; see "The lid fan"),
`wardrive esp` (`off`, `on`; lets a phone link to the device as a WardriveESP board with no pairing;
see "The Bluetooth link"), `remember device` (`off`, `on`), `excluded ssids`, under `gps` the
`wait for gps` row (`off`, `on`; from the next launch, see "Positions") and the `gps update rate`
row (1 to 5 Hz; the receiver's fixes a second, the device's or a USB one, at once), the API keys:
`wdgwars`, `wigle name` and `wigle token`, and under `sd card` the `debug log` row (`off`, `on`; whether the device logs to its
microSD card) and the `speed` row (`8 MHz`, `20 MHz`; the card's bus clock), then the `format` row,
which formats the card (see "The SD card"). `scan plan` and `sparse nodes` read `no device` while
the link is down, and `sparse nodes` reads `even plan` under `even`; neither steps then. `debug log`
and `speed` read `no device` while the link is down and `no slot` on a device with no card slot, and
do not step. `excluded ssids` shows how many are listed, or `none`, and opens a page that lists
them. While an SSID is being typed there, every letter types, spaces included. `Enter` refuses one
that is empty, over 32 bytes, or already listed, and says why. `Enter` in the list sends it to the
engine, writes `excluded-ssids` and the remembered device but none of the rows, and returns to the
rows; edits to the rows stay pending. On a key row, letters type, so `h` `j` `k` `l` `q` neither
move nor close; `↑` and `↓` leave it, and the footer shows the `ctrl-u` tip while the row holds
text. `wdgwars`, `wigle name` and `wigle token` show their last three characters, up to six
bullets before them, and from ten characters their first one to three. `Enter` sends the rows to the engine and writes every row shown
but `channels`, `scan plan`, `sparse nodes`, `fan`, `wardrive esp`, `debug log` and
`speed` to `excluded-ssids`, `[device]`, `[gps]` and `[api-keys]`, whatever was there, and settings
closes. `gps update rate` goes to the engine and to a USB receiver only when it moved, which sets
the receiver at once; unmoved, `rate-hz` stays as the file had it. `channels`, `scan plan`,
`sparse nodes`, `fan`, `wardrive esp`, `debug log` and `speed` go to the device only when their rows moved, and
none is written to `wartui.toml`; `scan plan` and `sparse nodes` go together when either moved. The
device keeps `channels`, `scan plan`, `sparse nodes`, `fan`, `wardrive esp`, `debug log` and
`speed`. The scan type has no row: it is picked as the run starts (see "Picking the scan"). If
the engine is not accepting commands, nothing is sent or
written, and settings stays open with its edits. The device splits the channels again as soon as it
takes new channels or a new planner, and sends each node its new share at once. A node empties its dedup ring when
its share changes, and its next heartbeat shows the share held.

## How channels are assigned

**The device's planner splits the channels, and nothing else does.** It deals them across every
heartbeating, sniffing node, sends each its share, and reports the plan to the host, which shows
it. It splits them again when that set changes, the Bluetooth scan moves (§ "Bluetooth"), or the
channels, the planner or its sparse node count changes (§ "Choosing channels"). A change to the set waits half a
second for the rest of its group, so nodes that drop off or return together cost one re-cut. The
header shows `4 of 5`: four of the five nodes heard hold a share.

**`run` starts the scan, and a clean quit stops it.** A device found stopped starts in the run's
scan type. A `run` that is killed leaves the device scanning. One found scanning, left so by such a
run or by `wartui scan start`, is stopped and started again in the run's scan type, whatever it
held, so every node's dedup ring starts empty. The start waits for a GPS fix (§ "Positions"); a device found scanning is still stopped at
once. A reconnect later in the run leaves the
scan alone and takes its mode as the run's. After that, a status naming another mode than the
run's asks for the run's again, and a device that reboots mid-run, and so boots stopped, is started
again. The device
scans on through host silence until told to stop; `wartui scan` starts and stops it with no run
attached (§ "The scan").

**A share counts once the node's heartbeat says it holds it.** Every heartbeat carries the epoch
the node holds, and a share's `…` goes once it matches. A wide block's `channels` line gives the
share's count, and the line under it as much of the list as fits, because a round-robin share is a
dozen scattered channels, too many for one line.

## Bluetooth

**At most one node scans Bluetooth, none by default, and it is that node's whole job.** Picking
`wifi + bt` as `run` starts, or `--scan wifi-bt`, asks the device to add Bluetooth to the scan for
the whole run, and `wartui scan start --bluetooth` does the same with no run attached. The device picks the node: the
highest slot that can scan, kept while that node stays, and none while only one node can scan.
That node's block reads `bluetooth` where its channels would be, since it is dealt no channels, or
`bluetooth…` until its heartbeat says it holds the scan, and its border turns blue. The header
shows `scan wifi + bt`, or `scan wifi + bt waiting for a second node` while no node can take it.
`wartui status` prints a `scan` line and a `bluetooth` line naming the node's slot, or `none`.

**It costs a whole node because Wi-Fi and Bluetooth share one 2.4 GHz antenna.** A Bluetooth
controller left free takes it whenever the node is otherwise idle
([`docs/phase-2-findings.md`](../../docs/phase-2-findings.md)), so the node holding the scan sniffs
no Wi-Fi. With nothing else to do, the scan runs **back to back**.

The device is one sniffer short, and the channels are split again the moment the scan moves:
giving it away grows every other share, taking it back shrinks them.

## Choosing channels

The device holds the channels: it keeps them in its own flash, boots into them, splits them, and
reports them in every status. A device with nothing stored holds `all`, the default: everything a
node can tune, 2.4 GHz 1–13 and all of 5 GHz including UNII-4 (169, 173, 177). A node only parks
and reads beacons, so the channels set where it listens, never what it emits: the choice is
coverage, not legality.

| Setting | 2.4 GHz | 5 GHz  | Channels |
|---------|---------|--------|----------|
| `all`   | 1–13    | 36–177 | 41       |
| `us`    | 1–11    | 36–165 | 36       |
| `eu`    | 1–13    | 36–140 | 32       |

`us` is what the FCC permits: no 12, 13, or UNII-4. `eu` is what ETSI permits: 5 GHz stops at 140,
because 144's twenty megahertz cross the 5725 MHz edge and 149 up is another band. Channel 14 is in
none; `esp-radio` cannot reach it.

Set them from settings (`c`) or with `wartui channels`; see "Setting the channels".

An assignment's forty-two-bit mask can name any subset, and the device deals it with one of two
planners, set from settings (`c`): `scan plan` and `sparse nodes`. The device keeps both in its
own flash, as it keeps the channels. A device with nothing stored deals `weighted`, with
`sparse nodes` `auto`.

**`even` deals round-robin from one order**: 1, 6 and 11, then the rest of the channels ascending.
Position _k_ of that order goes to sniffing node _k mod n_, so 1, 6 and 11 land on the first
three. They are the busiest channels, so no node carries two of them once three nodes sniff.
Shares differ by at most one channel. Every node carries both bands while each band has a channel
for it. A block split would put one node on all of 2.4 GHz, and losing it would blind the device to
that band until the next re-cut landed.

**`weighted` gives the quiet 5 GHz channels to a few sparse nodes**, because those channels take a
large share of the nodes' radio time for few networks. The other nodes sweep shorter and visit the
busy channels more often. The busy channels are all of 2.4 GHz and the ten 5 GHz channels that
yield most: 36, 44, 157, 100, 149, 153, 48, 40, 161 and 112. Every other 5 GHz channel the
device holds is quiet. The deal:

1. **The sparse nodes are the highest sniffing slots.** `auto` asks for one per five sniffing
   nodes, rounded up; `1` to `4` ask for that many. Either is capped so three busy nodes remain,
   and so no sparse node is left without a quiet channel.
2. **Each sparse node holds quiet channels only**, dealt round-robin across them, so it holds
   5 GHz only.
3. **The busy nodes take the busy channels** in the order 1, 6, 11, the rest of 2.4 GHz, then the
   ten busy 5 GHz channels in yield order.
4. **The first lap goes to every busy node in turn, and every later lap starts at the fourth**, so
   the nodes holding 1, 6 and 11 never hold more than another busy node, and busy shares differ by
   at most one.
5. **It deals as `even` instead** when fewer than four nodes sniff, when the set holds no quiet
   channel, or when it holds fewer busy channels than there are busy nodes.

`us`, ten sniffing nodes, `auto`, two sparse nodes:

| Node | Share                                | Sweep  |
|------|--------------------------------------|--------|
| N1   | 1, 157                               | 250 ms |
| N2   | 6, 100                               | 250 ms |
| N3   | 11, 149                              | 250 ms |
| N4   | 2, 8, 153                            | 375 ms |
| N5   | 3, 9, 48                             | 375 ms |
| N6   | 4, 10, 40                            | 375 ms |
| N7   | 5, 36, 161                           | 375 ms |
| N8   | 7, 44, 112                           | 375 ms |
| N9   | 52, 60, 104, 116, 124, 132, 140, 165 | 1 s    |
| N10  | 56, 64, 108, 120, 128, 136, 144      | 875 ms |

Every busy node holds both bands while each band has a busy channel for it. `eu` has six busy
5 GHz channels, since it stops at 140, so with more than six busy nodes some hold 2.4 GHz only.
`weighted` is the default because its busy nodes visit the busy channels more often. No drive has
measured whether it catches more networks than `even`. `even` stays selectable in settings.

A phone linked over the WardriveESP service names its own channels, and its list replaces the device's
channels for its scan. The device deals it with the same planner, so a short list, or one with no quiet
channel, deals as `even` does
([`docs/wardrive-esp.md`](../../docs/wardrive-esp.md) § "How the fleet maps onto one board").

Every change to the nodes splits the channels across _every_ node again. The device sends each
changed share at once, and each node's next heartbeat shows it held, so the nodes converge within
one heartbeat interval. A share the split leaves unchanged is not sent again, so unchanged nodes are
left alone.

**A node can report a channel outside its share.** 2.4 GHz channels are 5 MHz apart but 20 MHz
wide, so a node on 2 hears 1 and 3. A strong access
point is heard well beyond its own channel, and an access point may send copies of its beacon across
its width. A node reports the channel the beacon names when it is a scan-table channel the node
could have heard: any 2.4 GHz channel when parked on 2.4 GHz, or one within 160 MHz on 5 GHz, so a 5
GHz node can report a nearby 5 GHz channel too. Otherwise it reports the channel it was parked on,
which covers vendor gear that names a number off the channel list. About a quarter of access points
reach more than one node. `export` keeps the strongest per recapture window, so this costs only
rows in the capture.

## Positions

Each observation gets the best position available, resolved fresh: GPS, then `--lat`/`--lon`, then
none. The GPS is a receiver named with `--gps PATH`, then the device's receiver, then one the host
found, each while its fix is recent. What a phone's or the Pager's own radios heard is placed where
the host was when it was heard (`docs/sources.md` § "Through the engine"). Rows
record which tier answered, so a garage-to-road capture is honest about both. A row's stored source
is `gps`, `static` or `none`. A fourth, `platform`, is a phone's location services, which no
`wartui` command feeds. No record is dropped
for lack of a position, but **WiGLE rejects rows without coordinates**: a capture with none exports
nothing and says how many networks it left out.

- **A device with a GPS receiver is the position source while it has a fix.** The device reads a
  u-blox receiver on its I2C (GPIO7/GPIO8) and forwards its bytes; see
  [`firmware/p4-bridge/README.md`](../../firmware/p4-bridge/README.md) § "GPS". The host's own search
  stands down while the device's receiver is sending sentences, with or without a fix, letting go
  of any port, so `g` shows it finding satellites. The search resumes once the last sentence is
  older than `--gps-max-age`, or the device disconnects. After a reconnect it stands down again on
  the first new sentence. A port named with `--gps` is always read, and its fix goes ahead of the
  device's. wartui sets the receiver to `[gps] rate-hz` fixes a second (default 5) on every
  device status poll, and at once when settings' `gps update rate` moves. The receiver sends `GSA`
  and `GSV` only while `g` is open on it, once a second, so its satellites take about a second to
  show. While `g` is closed, the waiting-for-GPS pop-up says `fix` rather than `3D fix`. `g` reports on a port named with `--gps` when there is one. Otherwise it
  reports on the device's receiver while it is sending sentences, or when a device is connected and
  no host receiver is read or found, and shows `device` as its port.
  `wartui sniff --verbose` prints the receiver's raw stream.
- **The device's receiver starts warm.** Once it has held a fix for 90 s, and every 10 minutes
  after, `run` asks it for its navigation database (orbits, almanac, satellite health, ionosphere
  and UTC) and keeps it in `gps-aid/` in the state directory, one file per device, with the last
  position. A quit saves the position again. At the receiver's next power-up, or when it is plugged
  back in, `run` writes the database back with that position, unless the receiver already holds a
  fix. Orbits under about 4 h old give a near-hot start; older, the almanac and position still give
  a warm one. The time goes too when the host's clock is trusted: macOS is trusted, and a Linux
  host is once an NTP client has synchronized or is disciplining its clock by the run's start
  (`timedatectl`'s `System clock synchronized`, or busybox ntpd's `STA_PLL` on OpenWrt). The ask
  waits while `g` is open or the run waits for a fix, since both have the receiver send its sky. The
  log (`--log-file`) gets a `gps aiding sent` line: messages `sent`, `acked` and `refused`, the
  database's age in `saved_age_s` (negative when the clock that saved it ran ahead), and whether the
  `position` and `time` went. `gps fix held` says `aided=true` after one. Another type of receiver on
  the same device refuses the database, which the line counts, until it saves its own. `--no-gps` and
  `--sim` keep no database.
- **`--lat`/`--lon` is for testing only.** WDGWars and WiGLE ban fixed positions, so the capture is
  marked as test data: `upload` refuses it, and `export` warns.
- **A receiver is found without being named.** Each serial port that is not the device or a node is tried
  at 115200, 38400, 9600, then 4800 baud. The first with two checksum-valid sentences is kept.
- **Self-naming ports (`u-blox`, `GPS`, `GNSS`) only go first.** Common pucks sit behind a generic
  USB-to-UART chip that names nothing, so reading the port settles it.
- **The search writes nothing and never opens an Espressif port.** That keeps it clear of the device
  search, which transmits into whatever it opens.
- **`--gps PATH` pins one receiver**, when several are attached or the search picks wrong. Baud
  rates are still tried unless `--gps-baud` names one, and one valid sentence settles a named port.
- **`--gps device` reads the device's receiver only.** No host port is opened or searched, so
  `--gps-baud` is refused with it.
- **`--gps` with `--gps-baud` skips the probe.** Nothing is left to detect, and a terse receiver
  could otherwise be refused for saying too little in one window.
- **`--no-gps` turns the search and the device's receiver off; `--sim` turns the search off unless
  `--gps` is given.** Simulated nodes are for working with nothing plugged in, not for opening every
  serial port.
- **Any NMEA 0183 serial receiver works.** `GGA` and `RMC` give the position. Altitude, satellite
  count, and an accuracy estimated from HDOP reach the export. `GSA` and `GSV` are read for `g` only.
- **`run` sets a USB receiver to `[gps] rate-hz` too.** Once the search has settled on a port, or
  `--gps` names one, `run` writes the rate once the receiver speaks on each open of the port, and
  whenever settings' `gps update rate` moves. A write that fails is tried again each second while
  the port stays open. It turns the receiver's `GSA` and `GSV` on, once a second, only while `g` is
  open, and `GLL` and `VTG` off. A u-blox (6, 7, M8, M9 or M10), a MediaTek or an Airoha receiver,
  such as Quectel's LC29H, takes it; any other keeps its own rate. The receiver keeps none of it
  through a power cycle, so `run` writes it again each time the port opens. A slow line holds the
  rate lower, and lower still while `g` is open, since the sky's `GSA` and `GSV` share the line: at
  4800 baud 2 Hz, or 1 Hz with `g` open; at 9600, 5 Hz, or 1 Hz with `g` open; at 19200, 5 Hz, or
  3 Hz with `g` open; from 38400 up, the rate set.
  Beyond that the receiver would drop sentences. A u-blox on its own USB, with no serial chip, has
  no line to share, so it runs at the rate set. No other command writes to a receiver.
- **`g` shows why a receiver will not lock.** The left side has the fix: 2D or 3D, satellites used,
  time, position, speed, the HDOP accuracy estimate (not a measurement), the port and the rate. The
  right side lists each satellite in view with its signal strength and whether the fix uses it.
  `Esc`, `q` or `g` closes it.
- **`g`'s `rate` row is the rate the receiver runs at**, from the times of its own fixes:
  `rate 5 Hz`, or `rate —` before two fixes in a row. Once it has run below the rate it was set to
  for 5 s, the row names that rate too: `rate 1 Hz, asked 5 Hz`. The device's receiver is set to
  `[gps] rate-hz`, and a USB one to what `run` last wrote to it, so a receiver that ignores the
  setting, or a slow line that holds the rate lower, reads as the rate it runs at.
- **A named receiver that is missing is a fault; an unfound one is not.** `--gps` asks for a port,
  so its absence is reported as a fault: `this PC's gps unreadable: could not read PATH`, and the
  header reads `gps: could not read PATH`. The fault is only about a receiver on the host's USB:
  the device's own receiver never raises it. The OS's words for it go to the log (`--log-file`).
  A receiver the search found and lost reads `PATH is no longer attached` when it was unplugged,
  and `PATH stopped sending NMEA` when it is still plugged in. When neither the host nor the device
  has a receiver, the header reads `gps no receiver`. Until the device says whether its port has
  one, it reads `gps connecting`.
- **A fix must be recent.** Past `--gps-max-age` seconds the position falls back a tier and the
  header says `gps fix is stale`. At driving speed a minute-old fix is another neighborhood, and
  falling back beats quietly claiming it. The reader logs that age limit too, even when the receiver
  is silent. The last fix is retained; a new fix logs recovery.
- **`run` holds the scan until a receiver has held a fix for 2 s**, so the capture's first rows
  carry a position. Held means fix reports with no report of no fix between them, the latest less
  than 1.5 s old: one fix from a receiver that then goes quiet does not count. Meanwhile a pop-up
  shows the receiver's status, and `g` opens the GPS modal over it to show why a receiver will not
  lock. `Enter` starts this run's scan without a fix. Ticking `skip this wait at every launch`
  with `Space` writes `[gps] wait-for-fix = false`, and `wait for gps` in settings (`c`) turns the
  wait back on from the next launch. The wait happens once: a
  device that reboots later in the run is restarted at once. There is no wait with `--no-gps`,
  with `--lat`/`--lon`, or under `--sim` unless `--gps PATH` names a port. A run whose receiver is
  missing shows `no receiver found` in the pop-up until `Enter`. While it waits, the device's
  receiver sends its sky as though the GPS modal were open, and the log (`--log-file`) gets a
  `gps searching` line every 30 s: satellites in view, tracked and used, the best signal, and how
  many are strong (30 dB-Hz and up). The `gps fix held` line that ends the wait gives how long it
  took and the device's uptime.
- **The receiver runs on its own thread; nothing blocks on it.** The view comes up at once, and the
  header shows `gps scanning /dev/… @38400`, `gps searching`, `gps ok, 8 sats`, `gps fix is stale`,
  `gps no receiver`, or the port's error. The search keeps running there, so a puck replugged into
  a *different* socket is found under its new name.

## Reading the node blocks

The screen under the header is a strip and a grid of node blocks, one block per node, in slot
order. `←` `→` move the cursor by one block and `↑` `↓` by a row.
A screen too short for every row scrolls the grid, with a scrollbar at its right, and keeps the
selected block in view.

A block is titled by its node's slot label, `N1` up, printed under the node's USB-C port: the slot
its records come from. A capture stores the slot's bus name: `B1` is `N6` on the 10-node device and
`N8` on the 14, and on a device with no node slots a slot keeps its bus name. The selected block has a double border.

From 100 columns, a block has five labeled lines, six once any node has lost a batch:

| Line        | Shows                                                                                   |
|-------------|-----------------------------------------------------------------------------------------|
| `sightings` | Sightings recorded from the node                                                        |
| `lost`      | Batches lost between the node and the host, yellow when nonzero                         |
| `die temp`  | Its latest die reading, `—` for none, then `hot` and `supply drop` when they hold       |
| `channels`  | How many channels its share holds, `bluetooth`, `idle`, or `unassigned`                 |
| (list)      | As much of the share's channel list as fits, ending `…` when cut                        |
| (state)     | The node's state, below                                                                 |

The `lost` line appears on every block once any node has lost a batch, as the footer's `lost N`
does, so the blocks keep one height.

Narrower, a block has three: the sightings with the die reading at the right, the channel list
(or `bluetooth`, `idle` or `unassigned`), and the state.

The border takes the state's color: red for a fault, yellow for a warning, cyan for `rebooted xN`.
A node with nothing to report is green, or blue when its assignment carries the Bluetooth scan.
The state is spelled out as well, so color is never the only signal.

| State            | Meaning                                                                                                                              |
|------------------|--------------------------------------------------------------------------------------------------------------------------------------|
| `alive`          | Heartbeating, so it can be given channels                                                                                            |
| `stale`          | Still being heard, but not heartbeating, so it cannot be given channels                                                              |
| `not found`      | The device no longer hears its slot on the node bus: it lost power, crashed or was unplugged                                         |
| `radio off`      | Could not be sure its radio was silent, so it scans nothing until it restarts; see below                                             |
| `starting`       | Seen in the last 10 s, with its first heartbeat still to come; a node's sightings come first at every run start                      |
| `no heartbeat`   | Seen, but has never completed a sweep                                                                                                |
| `needs update`   | Runs an older major or minor of the node firmware, so wartui cannot read its frames; update it with `wartui update-nodes`            |
| `newer firmware` | Runs a newer major or minor of the node firmware than this wartui drives; update wartui                                              |
| `deaf on 48`     | Hears strong frames on those channels and misses weak ones; see "A node deaf on a channel"                                          |
| `rebooted xN`    | Its heartbeat counter fell, or its epoch went to 0 while it held its slot's share, so it has forgotten it; the device sends it again |

The channel lines' color shows where an assignment stands
([How channels are assigned](#how-channels-are-assigned)):

| Channels         | Meaning                                           |
|------------------|---------------------------------------------------|
| yellow, with `…` | In the device's plan, not yet adopted             |
| plain            | Adopted                                           |
| cyan             | The Bluetooth node                                |
| gray `idle`      | No share, because the device's scan is stopped    |
| gray `unassigned`| No share while the device scans                   |

The line under the grid shows the selected node's slot, its last two address octets, its
firmware and its latest die reading: `N1 57:84  v0.1.0  41 °C`, with `—` for a node that has
sent none, whose read failed or whose radio is off. The address reads `—` until the node's first heartbeat. `supply drop` follows it when the node's supply has fallen, and
`lost N` when the node has lost batches. It is the one place the main screen shows a node's
address, which `flash-nodes --skip` and the OS's device names go by.

The strip above the grid is titled by every Wi-Fi and Bluetooth sighting the capture holds. At its
left are the estimated unique access points and Bluetooth devices, in big digits at every screen
size, each with its count of sightings (`1,204 wifi`, `318 bt`). A capture started on `wifi` alone
shows no Bluetooth count, and one on `wifi + bt` shows 0 until it hears a device. Only a strip under
four rows or 24 columns prints the counts as one line of text. At its right is the number of Wi-Fi
sightings on each channel, one bar per channel the device holds, in scan-table order, with a gap
between the 2.4 GHz band and each 5 GHz run among them. A sighting on a channel outside them counts
in the title but has no bar. Before the device reports its channels, the chart shows all of `all`.
One row under the bars names each band's first channel and the last channel, plus 6, 11, 52, 116, 132
and 165 where each channel has two columns or more. A label without room is left out, and every
channel has a bar either way. Channel 14 is not charted, since no setting holds it, and neither is
Bluetooth, which has no channel.

A capture can take sightings from receivers on the host beside the nodes, such as a phone's or the
Pager's radios ([docs/sources.md](../../docs/sources.md)). Their Wi-Fi and Bluetooth sightings count
in the big figures, and cell towers do not. The footer gives the receivers a line under its totals,
which the grid gives up a row for:
`simulated Wi-Fi 1,204 · simulated Bluetooth off · simulated cell 311` under `--sim`. Each names the
receiver and its radio, then its sightings in green while it records, or in yellow why it does not:

| State                        | Meaning                                                   |
|------------------------------|-----------------------------------------------------------|
| `waiting`                    | The platform is holding its scans back for now            |
| `not answering`              | It has said nothing for a while                           |
| `radio off`                  | Its radio, or a service its scan needs, is off            |
| `not allowed`                | The platform refused it, as with a permission not granted |
| `no radio`                   | The host has no such radio                                |
| `off`                        | Not turned on, or not wanted by this run; plain           |

With only the nodes scanning there is no such line, and the screen is as above. `--sim` runs a
simulated Wi-Fi source, a Bluetooth one and a cell one beside its nodes, the Bluetooth one `off` in
a Wi-Fi run.

The firmware is its version. A node on an older version than this build's adds an arrow and this
build's version: `v0.1.2 ↑v0.1.3`. A different patch is still driven; an older major or minor is
`needs update` and a newer one `newer firmware`.

Either warning is yellow on that line and in the block, and turns an `alive` node's state and
border yellow too; any other state keeps its own color:

| Reading | Warns at                               | Why                                         |
|---------|----------------------------------------|---------------------------------------------|
| Voltage | 150 mV or more below its first reading | The node's supply fell; only a change shows |
| Die     | 70 °C or above                         | A warning; the die runs hotter than ambient |

The voltage is the chip's 3.3 V rail, not the board's 5 V input. No figure is shown, because each
chip reads low by an offset of its own: two boards a meter put at 3.288 V and 3.294 V read 3.136 V
and 2.980 V. So the first reading since wartui started is that node's baseline, through its reboots,
and the warning clears if the reading recovers. A node already low at its first heartbeat cannot be
seen this way.

A `stale`, `not found`, `radio off`, `no heartbeat`, `needs update`, or `newer firmware` node is out
of the plan: nothing sent would reach it, it scans nothing, it has not yet said what it is, or its
frames are not this build's, so its share might be nobody's. Its state names which, because the fix
differs: wait for a heartbeat, find out why heartbeats stopped, check the node's power and seat,
restart the device, update the node with `update-nodes`, or update wartui. Heartbeats from a
`needs update` or `newer firmware` node are not counted among the footer's frames from an older firmware.
Once its heartbeat has named its version, its sighting batches are, since none of them is recorded.

**A `radio off` node could not be sure its radio was silent**, so it scans nothing: a node must
never transmit Wi-Fi ([docs/node-silence-findings.md](../../docs/node-silence-findings.md)). Its
channels go to the other nodes. It still heartbeats and takes updates. Restart the device, and
update the node with `wartui update-nodes` if it comes back.

`stale` and `no heartbeat` are deliberately distinct from silence and from each other. wartui keeps
two clocks, so a node that streams observations but loses heartbeats doesn't age out and churn every
node's share.

**An `alive` node gone quiet is usually fine.** A node reports each address once and holds it back,
so a stationary node goes quiet after reporting everything in range. That memory lives on the node
and survives into your next session. A held address is reported again a minute after it was last
reported, or sooner if heard at least 5 dB louder (10 dB for a Bluetooth device). A reboot, or a
change of share or Bluetooth role, empties it.
`crates/wartui-proto/src/dedup.rs` explains why.

| Header says            | Meaning                                                                  |
|------------------------|--------------------------------------------------------------------------|
| `scan —`               | The device has not reported its scan yet                                 |
| `scan stopped`         | Every node idles; the run starts the scan once a receiver holds a fix    |
| `scan wifi`            | Every node in the plan sniffs Wi-Fi                                      |
| `scan wifi + bt`       | And a node holds the Bluetooth scan                                      |
| `scan wifi + bt waiting for a second node` | Bluetooth is asked for, and fewer than two nodes can scan |
| `waiting for nodes`    | No node has heartbeated yet this session                                 |
| `N need update`        | Heard only from nodes on an older minor; `N newer firmware` for newer ones |
| `all nodes silent`     | Nodes were seen, but none is heartbeating now                            |
| `N alive, none usable` | Heartbeating, but none can be assigned channels; the node blocks say why |

The footer shows faults only once they happen, so a clean run has a clean footer:

- **``run `wartui update-device`: device firmware 0.0.9 is older than wartui 0.1.0, which only
  updates or resets it``**, first and in place of `link down`: the device runs another major. The
  two share only the part of the link that names, updates and resets the device, so no capture
  runs and no scan starts until it is updated. **`update wartui: …`** says the device's major is
  the newer one. **``run `wartui update-device` to put this build's firmware on the device: …``** is a
  device on this major whose announcement this build cannot read: another build of the same
  version, one that changed a message without the version bump. Any other command refuses such a
  device with the same line.
- **`update wartui: device 0.2.0 is newer than wartui 0.1.0`**, a line of its own below the
  totals: the device runs another minor. Not a fault: the capture runs, and the older end lacks
  only what the other's minor added, which an update brings. **`update-device: device 0.1.0 is
  older than wartui 0.2.0`** is the other way round.
- **`disk 812 MB free: the capture stops at 256 MB`**, a line of its own below the totals: the disk
  holding the capture is under 1 GB. Not a fault yet; see "When the disk runs short".
- **`disk full: 1,204 rows not saved`**: the disk holding the capture has no room. Each write that
  fails loses its rows, at most a second's, and the capture stops itself within 5 s.
  **`write failed: 1,204 rows not saved`** is a write that failed for another reason, which the log
  names ("When nothing arrives"). A full disk stays named once seen, whatever fails after it.
- **`not saved 1,204`**: rows dropped because the capture's write queue was full: the disk is too
  slow for the rate of sightings. These are not in the count above.
- **`lost N`**: whole batches missing between node and host, summed over every node, from gaps in
  each batch's sequence number. It appears once any node loses one, and each node's own count is
  its block's `lost` line. A sequence advances only when the P4 acknowledges a batch, so a gap is
  lost after the P4 took it, in its queue or on USB, not on the node bus. A batch is up to about a
  dozen access points, hidden until the node's five-minute refresh. Each gap is a `batch_gap` row;
  summing its `lost` per node gives that node's share of the total. A gap after a batch replayed
  from the device's backlog is not counted, because those batches were dropped while no host was
  reading.
- **`buffer full wifi N  ble M`**: a line below the totals, counting distinct networks and
  advertisers a node heard but had no room for in that dwell or scan, across the nodes, this session. It
  appears when a count passes zero, omits a kind still at zero, and stays. Not a fault: an address
  turned away is not held back, so the next pass reports it; only one never heard again is lost.
  A steadily growing count means a buffer too small for the area.
- **`garbled N`**: USB frames from the device the host could not decode: the framing or the
  checksum failed, or the frame was cut short. What arrives before the device's first `Ready` is
  not counted: it is left over from before the connection. A device on another major is not
  counted here: its messages are skipped unread. A few after a device reset are its bootloader's
  log and the half-frame the host caught while the framing resynchronized, which it does on its
  own. A count that climbs by the second is the host's USB
  path mangling the device's longer bursts: a Raspberry Pi 5 or CM5 does it to the GPS batches and
  the 5 s log burst whenever the device is plugged straight into the Pi, and a USB 2.0 hub between
  them stops it (`docs/p4-host-uart-findings.md` § "A Pi 5 host corrupts long bursts"). Sighting
  batches are usually too short to be hit, but a full one from a dense area is as long as the GPS
  batches that fail, and a batch that fails is a `lost` batch, so a Pi host needs the hub for every
  drive. With `--log-file` and
  `RUST_LOG=wartui_bridge=debug`, each one is logged as `undecodable frame` with its cause, its
  length, its place in the `read()` that delivered it, and its bytes as hex, which is what tells a
  truncated frame from a merged or reordered one.
- **`channels All: 169-177 not scanned, no node can tune to them`**: channels the device holds that
  its plan gives no node, because none in the plan can tune them, such as 5 GHz with only 2.4 GHz
  nodes. `wartui status` and `wartui scan` print them as `unswept`.
- **`N frames from an older firmware — update`**: nodes mid-upgrade, speaking a wire format this
  host does not, so it appears only here.
- **`device dropped`**: frames lost since this host attached. `wartui status` reports the total
  since the device booted, which is large and harmless on a device left powered with nothing
  listening. Every status reply is kept as a `bridge_status` row, with its since-boot counts and
  radio link counters, and a `bridge_queue` row per queue it reported.
- **`fan stopped at 40%: unplugged or stalled`**: the device read no tach pulse over a whole second
  at 20 % or more, where the fan always turns. Check the fan header. Below 20 % nothing is raised,
  since the fan may stop there by design.
- **`N10 deaf on 48; select it and press p to power-cycle it`**: a node is deaf on those channels
  and the run left it so: `--keep-deaf`, the node did not recalibrate when asked, or the run has
  waited a minute to ask it. **`N10 still deaf on 48 after recalibrating; select it and press p`**
  is a node deaf again after the run's one try. See "A node deaf on a channel".
- **`N10 was deaf on 48; recalibrated`**, a line of its own below the totals: the node recalibrated
  its receiver when the run asked, and is not judged deaf since. Not a fault.
- **`N3 restarted: brownout`**, with `(×3)` after repeats: a node restarted during the run for a
  fault, and the line stays for the run. `brownout` means check that node's supply, unless it came
  as the node supply returned: the nodes then start together, and some may brown out once.
  `software`, `watchdog` or `lockup` is the firmware; `unknown` is a cause this build cannot name. A
  power-on or a reset over USB is not shown.

### A node deaf on a channel

A node can be deaf on a channel: it hears strong frames there and misses weak ones, so the
capture loses that channel's distant networks. The nodes start close together, which can leave one deaf,
so after any start the device has each recalibrate its receiver, one at a time. With 14 nodes that
is done about 12 seconds after they start, and it cures most nodes that start deaf.

A run judges each node's channels from the counts it reports, for as long as it runs, and a node's
block reads `deaf on 48` once one is judged deaf. So a node that goes deaf during a run is caught
too.

A channel's dwells and frames count only while the device moves: 50 m or more within a minute, or
further when the positions are less exact. One stray fix does not count as moving. A parked node
hears the same few networks over and over, so strong frames alone say nothing about it. A weak frame
shows the node hears, so the weakest frame always counts. Nothing is judged while the device is
parked, with no GPS fix, or on `--lat`/`--lon`.

A channel is judged in windows. One closes when its counts, made while moving, reach either row,
and the next starts from nothing:

| A window closes at         | It is deaf when its weakest frame is     |
|----------------------------|------------------------------------------|
| 1,000 dwells and 50 frames | −85 dBm or stronger on 5 GHz, −91 on 2.4 |
| 2,000 dwells and 5 frames  | −85 dBm or stronger on 5 GHz, −91 on 2.4 |

A window whose weakest frame is −60 dBm or stronger is not judged. It heard only a transmitter in
the car, such as a phone's hotspot or a dashcam, which says nothing about how well the node hears.

| Since the node started or recalibrated | The channel is judged deaf after |
|----------------------------------------|----------------------------------|
| No window has been healthy             | One deaf window                  |
| A window has been healthy              | Two deaf windows in a row        |

A window that is not judged between two deaf ones does not break the row.

A channel judged deaf stays so until the node recalibrates or restarts.

A channel that hears no frame is never judged, and a quiet one is judged at 2,000 dwells. On real
drives a channel deaf from the start reaches its counts 4 to 11 minutes in, and a quiet one on a
node holding eight channels in about 34. Counting only while the device moves adds a median of 1.5
to 3 minutes, and 19 at worst. A channel that goes deaf mid-run is caught at the end of its second
full window after that.

A run with its scan started asks a deaf node to recalibrate, once. That takes about 45 ms, and the
node keeps its channels. The run asks one node at a time, since two nodes recalibrating at the same
moment spoil each other's result. So it waits until 20 seconds after any node joins or restarts, or
the device reconnects, by when the device has had every node that started recalibrate. It asks a
node that has left the bus or gone silent only once it is back. The footer then reads
`N10 was deaf on 48; recalibrated`, and the node is judged afresh. A node that recalibrates for the
device while it waits is judged afresh too, and is asked only if it is judged deaf again.

When something holds the request back for a minute, such as another node restarting over and over,
the footer reads `N10 deaf on 48; select it and press p to power-cycle it` until the request goes
out.

Do not count on this to cure a deaf channel. On the one drive that could judge it, the node stayed
deaf ([`docs/deaf-calibration-findings.md`](../../docs/deaf-calibration-findings.md#two-drives-on-node-090)).
A node deaf again after it gets no second try: the footer reads `N10 still deaf on 48 after recalibrating; select it and press p`. A
run never power-cycles a node itself. `p` holds the node off for a second, and its channels go
unswept for a few more.

`wartui run --keep-deaf` leaves a deaf node as it is, for a bench that measures deaf nodes. On a
drive the block still reads `deaf on 48`, and the footer `N10 deaf on 48; select it and press p to
power-cycle it`. On a parked bench neither ever does, but the capture's `listen` rows still hold
every count. The Pager and the phone always recalibrate a deaf node once.

The capture keeps a `deaf_pair` row for each channel judged deaf, with the counts of the window that
settled it and a `tier` naming the row of the first table that closed it (`frames` or `few_frames`).
Its `action` is `calibrate` when the run set out to ask the node to recalibrate for it, and `none`
when it did not. A `calibration` row is a node's answer, to the device after a start or to the run:
`calibrated`, `not_calibrated`, `radio_off` or `updating`, and how long it took when the node tried.
A request of the run's that got no answer has a row saying why: `undelivered`, `no_answer`,
`link_lost` or `restarted`. A `power_cycle` row holds the device's answer to each power-cycle you
asked for. `capture.recover_deaf` says whether the run recalibrated deaf nodes.

## The Bluetooth link

**`--link bluetooth` reaches the device over Bluetooth instead of its DATA port.** `run`, `status`,
`sniff`, `reset`, `power-cycle`, `fan`, `channels`, `scan`, `sd`, `update-device`, `update-nodes`, `bluetooth forget`
and `bluetooth wardrive-esp` take it. `[device] link = "bluetooth"` makes it the default, and `run` saves the link it connected
over there. A `--device` path is always USB, and `--link bluetooth` refuses one. Updates over
Bluetooth are slower than over USB, and one that fails is recovered over USB ("Updating the
device"). Nothing scans for Bluetooth unless the link is Bluetooth. Every
command lets the device go before it exits, ctrl-c included, so the device never keeps serving a
PC that has gone. So a Bluetooth command takes about 3 s, 2 s of it BlueZ's own disconnect at
exit.

A Linux build links the system's libdbus, so building needs its headers: `dbus-devel` on Fedora,
`libdbus-1-dev` on Debian and Ubuntu.

**wartui finds the device by the id it advertises, its last two octets.** The name the OS's
Bluetooth settings show, `wartui XX:YY`, is a label and matched by nothing. `--device XX:YY`, or
the whole address, names the same board over either link, and no other device is taken. Without
one, wartui connects straight to the Bluetooth address it remembers, and otherwise scans for 12 s
and takes the one device it hears; several are refused. A remembered device that does not answer
is tried once that way: after that wartui scans, takes the remembered device when it hears it, and
another only while it does not. Once a device has answered, the run stays with it. `reset` never
scans for an unnamed device: it needs `--device` or a remembered Bluetooth address, and sends its
`Reset` once the device has announced itself.

**The PC pairs with the device once, with `wartui bluetooth pair`.** The device serves only a
paired, encrypted host. An unpaired PC is refused with `the device XX:YY refused this PC over
Bluetooth because they are not paired`, or, when the device only drops it about 10 s in, `the
device XX:YY dropped this PC over Bluetooth before serving it`. A P4 reset or a weak signal at that
moment reads the same, so the second is no proof. BlueZ never pairs on its own, so on Linux `pair`
does it:

```sh
wartui bluetooth pair                 # the device on USB, else the remembered one, else the one heard
wartui bluetooth pair --device 44:C0
```

1. **It opens the pairing window.** A device lets a new host pair only inside its window: 120 s
   after it powers up, while it holds no bond, and 120 s after a host on USB opens it. When the
   device answers on USB, `pair` opens it there. Otherwise, pair within 120 s of powering the
   device up.
2. **It scans for the device's id and pairs through BlueZ.** The pairing is Just Works: nothing to
   type, nothing to confirm.
3. **It proves the bond.** It connects once and asks the device whether this PC is encrypted and
   bonded, then prints `wartui XX:YY paired and bonded, N bonds stored`, naming the device as it
   advertises, or `device XX:YY` when the OS heard no name. Over USB first, the device serves it
   15 s after USB stops.

A PC BlueZ already lists as paired is checked first. When the device refuses it as not paired,
`pair` removes the pairing and pairs again, since BlueZ never does. A pairing the device refuses is
removed too, and the run fails: `its pairing window is most likely closed` names both fixes, the
USB cable or a power cycle. A device that only drops this PC, or does not serve it within 40 s,
proves nothing about the bond: `pair` removes nothing, says `It may be in use over USB`, and asks
for another try. A failure of this PC's own Bluetooth reads `this PC's Bluetooth failed the
pairing`, or `this PC's Bluetooth service did not answer; check it is running`, and BlueZ's words
for it go to the log (`--log-file`). When the device has forgotten this PC, `pair --fresh` removes this PC's
pairing first and pairs again; on other OSes, remove it in the system's Bluetooth settings. `pair` saves nothing to `wartui.toml`; the next `run --link bluetooth`
remembers the device. On other OSes `pair` opens the window and stops: the OS pairs on the first
`--link bluetooth` connection inside it.

**On macOS that connection raises a pairing dialog; click Connect.** About 3 s after it connects,
a few seconds into the command, the command says so:

```
pairing: click Connect if macOS shows a dialog for XX:YY
```

It waits up to 30 s for the click, so one command pairs and is served: run `wartui bluetooth pair`
over USB, then `wartui status --link bluetooth`. Once the click lands, the command prints
`waiting for XX:YY to answer`, and `run` shows it as its footer line until the device answers. A
dialog left unclicked ends with the device dropping the Mac 30 s after it connected, as `refused
this PC over Bluetooth because they are not paired`: run the command again inside the window, and
click. A bonded Mac sees no dialog and no notice. A Mac that still holds a bond the device has
dropped cannot connect at all. It reads `could not connect to XX:YY in 10s, though it advertises`, or
on macOS 27.3.1 `the Bluetooth connection to XX:YY dropped before the device answered`. The fix is
the same: forget the device in System Settings → Bluetooth, then pair again inside the window.

On a desktop with a Bluetooth agent, the first `--link bluetooth` connection inside the pairing
window may raise the desktop's own pairing prompt. Accepting it pairs the PC. `wartui bluetooth
pair` needs no click.

**`wartui bluetooth forget` clears every bond the device keeps.** It sends that over `--link`, USB
by default, removes the device from BlueZ on Linux, and says what it costs: every other host that
paired with the device keeps a bond the device dropped, and cannot connect until it forgets the
device too, in its own Bluetooth settings, and pairs again. A Bluetooth host connected when the
bonds clear is disconnected, this PC too when `forget` runs over Bluetooth. With no bond, the
device's window stays open until a host pairs. When BlueZ will not remove the device, `forget`
says `could not forget … on this PC; remove it in the system's Bluetooth settings`. `forget` saves
nothing to `wartui.toml` either.

**`wartui bluetooth wardrive-esp on` lets a phone app read the device as a WardriveESP board,**
with no pairing. `off` stops it, and no word prints the setting. The device keeps it, off by
default, so a device set once serves a phone with no wartui host attached. The settings'
`wardrive esp` row sets it too. [`docs/wardrive-esp.md`](../../docs/wardrive-esp.md) says what the
app is sent.

```sh
wartui bluetooth wardrive-esp        # the setting now
wartui bluetooth wardrive-esp on
```

- **It is open.** While it is on, any phone in range can link, hold the device's one Bluetooth
  connection, and start or stop the scan.
- **The phone is the host.** It starts the scan when it links and stops it when it lets go. It
  reads Wi-Fi, or Bluetooth after the app's `bt on`, which one node scans. No capture is written:
  wartui records none of it.
- **USB takes the device from a phone**, as from a Bluetooth host. Any `wartui` command over USB
  but `ports` drops the phone, and the app links again by itself 15 s after USB stops.
- **A linked phone keeps a Bluetooth wartui host out**, and the reverse: the device takes one
  Bluetooth connection.
- **A phone that has linked to the device looks for it** whenever its Bluetooth is on, with the
  app closed too, at the address the WardriveESP service advertises from. With the setting off,
  or while USB holds the device, nothing advertises there and it cannot connect. With the setting
  on it connects, asks for nothing, and is dropped after 3 s. The WardriveESP service then rests,
  5 s at first and up to 30 s, while the wartui link stays reachable. An app opened during a rest
  links when the rest ends.

**The view's header names the link** after the device, apart from `bluetooth`, the node that
scans Bluetooth. The link's details are from the device's
latest status, and show only while the link is up:

| Header                                      | Meaning                                                              |
|---------------------------------------------|----------------------------------------------------------------------|
| `device 44:C0 v0.4.0 — over usb, connected` | The run reaches the device over USB                                  |
| `… — over usb; Bluetooth waits, connected`  | A paired Bluetooth host is connected to the device and waits while this run holds it: why a phone goes unserved |
| `… — over bluetooth, MTU 247, connected`    | The run reaches the device over Bluetooth, and its link: below MTU 247 it is slower. The device serves only an encrypted, bonded host, so the header does not repeat it |
| `waiting for device — over bluetooth`       | No device has answered over Bluetooth yet                            |

**`status` shows the Bluetooth host link.** Its labels are apart from `bluetooth`, the node that
scans Bluetooth:

| Line                                                                     | Meaning                                                         |
|--------------------------------------------------------------------------|-----------------------------------------------------------------|
| `host  usb`                                                              | Who the device serves: `none`, `usb` or `bluetooth`             |
| `host  bluetooth, encrypted and bonded, MTU 247, 2M PHY, 30 ms interval` | A Bluetooth host holds the device, and its link                 |
| `host  usb; a Bluetooth host is connected, …`                            | A Bluetooth host waits while USB holds the device, or is not let in: `not bonded` is one it refuses, a phone among them |
| `pairing  closed, 2 bonds stored`                                        | The window, `open for N s more` or `open until a host pairs`, and the bonds |
| `phones  wardrive esp on`                                                | Whether phones may link: `on` or `off` (`bluetooth wardrive-esp`) |
| `bluetooth host  pairings 1  failed_pairings 0  unbonded_kicks 0  …`     | The C6's counts since it booted: pairings that bonded and that failed, hosts dropped for holding no bond (a cleared one included) or for asking nothing after connecting, the last disconnect's HCI reason, stream bytes lost on the way to the C6 (`resynced_bytes`), and host writes dropped for a full queue |

**One host at a time.** USB wins: a USB frame takes the device from a Bluetooth host, as
`update-device` over USB does. The Bluetooth host stays connected and waits. The device hands it back 15 s
after USB falls silent, and the view reconnects without being asked. Meanwhile the view's border
is red and its footer says, plain rather than in the fault box, since nothing is broken:

```
  link down: the device is in use over USB; back 15 s after USB stops
```

`sniff` prints `# link down: the device is in use over USB`, then `# device …, firmware …` once the
device hands it back. The pairing notice is a plain footer line of its own too, while the OS's
dialog waits on the operator, and `sniff` prints it as `# pairing: …`. After the click and until
the device answers, the footer and `sniff` show `waiting for XX:YY to answer` the same way. A
Bluetooth connection with no answer after 20 s logs that a USB host may hold the device, and keeps
waiting. `wartui ports` and `--device` lookups over USB never take the device from a Bluetooth
host.

**A host other than wartui ends each write group with a write request**, and writes the rest
without response. A group is the frames the host has queued together, cut into writes, at most 7
of them: the C6 queues 8 writes and silently drops the rest, and its answer paces the host. **The
device serves an ATT MTU of 247**, so the host's Bluetooth stack keeps every write to 244 value
bytes and the application has nothing to do. On Android, ask for an MTU to write more than the
default of 23 allows.

**A paired host that connects and does not subscribe is dropped after 30 s**, so a phone's
background link cannot hold the device's one connection. wartui subscribes within a second or two.

**When the Bluetooth link does not come up**, the reason names the fix. A one-shot command such as
`status` keeps waiting through a failed try, since the transport tries again a second later, and
names the last one when its wait runs out. The OS's own words for a failure go to the log
(`--log-file`), beside the reason:

| Says                                                                  | Do                                                                   |
|-----------------------------------------------------------------------|----------------------------------------------------------------------|
| `no Bluetooth adapter is available`                                   | Turn the PC's Bluetooth on, and check its Bluetooth service runs     |
| `device XX:YY did not advertise over Bluetooth in 12s`, or `no wartui device advertised` | Power the device, and come closer. Another phone or computer may already be connected to it: USB takes it from a phone |
| `could not connect to XX:YY in 10s`                                   | Power the device, and come closer: a paired device is tried even when it is not heard. Another phone or computer may already be connected to it: USB takes it from a phone |
| `could not connect to XX:YY in 10s, though it advertises`             | On a Mac. Come closer. If the device dropped this Mac's bond, as after `forget`, forget the device in System Settings → Bluetooth, then pair again inside the pairing window |
| `several wartui devices advertise over Bluetooth`                     | Name one: `--device XX:YY`                                           |
| `could not connect to XX:YY over Bluetooth; check the device is powered and in range` | Power the device, and come closer |
| `the Bluetooth connection to XX:YY dropped before the device answered`, or `XX:YY connected over Bluetooth but did not answer` | Try again; if it repeats, power-cycle the device. On a Mac, if the device dropped this Mac's bond, as after `forget`, forget the device in System Settings → Bluetooth, then pair again inside the pairing window |
| `XX:YY did not answer as a wartui device over Bluetooth`              | The address may not be a wartui device: check `--device`             |
| `Bluetooth on this PC is not responding; check its Bluetooth service is running` | Restart the PC's Bluetooth service, or turn Bluetooth off and on |
| `link down: the Bluetooth connection dropped`, or `link down: the device stopped answering over Bluetooth` | Nothing: the link comes back by itself when the device is in range |
| `refused this PC over Bluetooth because they are not paired`          | `wartui bluetooth pair`; after `forget`, or a device that forgot this PC, `pair --fresh` |
| `dropped this PC over Bluetooth before serving it`                    | Try again: an unpaired PC, a P4 reset and a weak signal read the same. Then `pair` |
| `nothing has identified itself as a wartui device … over Bluetooth after …` | The device is in use over USB, or it is starting. Quit the USB program, or wait 15 s after USB stops. When this PC is not paired with the device, the message says so first: `wartui bluetooth pair`. When BlueZ holds a pairing the device may have forgotten, it says so: `wartui bluetooth pair --fresh` |
| `link down: the device is in use over USB`                             | Nothing: the device comes back 15 s after USB stops                  |
| `link down: wartui fell too far behind the device over Bluetooth`     | Nothing: the link comes back by itself. What the device reported meanwhile is lost |
| `pairing: click Connect if macOS shows a dialog for XX:YY`            | Click Connect within 30 s of connecting, inside the pairing window   |
| `waiting for XX:YY to answer`                                         | Nothing: the device answers at once, or 15 s after USB stops         |
| `no answer after waiting on the OS's pairing dialog`                  | Run the command again, inside the pairing window                     |
| `the device did not answer after the pairing`                         | Quit the USB program, or wait 15 s after USB stops, then run the command again |
| A desktop pairing prompt                                              | Accept it, or decline it and run `wartui bluetooth pair`             |

`status --link bluetooth` proves the link both ways. In its `bluetooth host` line,
`resynced_bytes` above 0 is host frames lost between the P4 and the C6, `dropped_writes` above 0 is
this host's writes lost on the C6, and `unbonded_kicks` is a host with no bond, or one that asked
for nothing after connecting, being dropped: often a phone or another PC. `last_disconnect` is an
HCI code: `0x08` the link was lost to range or RF, `0x13` the host closed it, as every command does
at exit, `0x16` the C6 closed it, and `0x3d` the encryption failed, as with a bond out of step. A
capture keeps every status's Bluetooth host link, and `wartui analyze` names the link and any of
those counts that rose.

## When nothing arrives

**wartui finds the device by asking.** It opens each USB serial port that could be the device, in
turn, and never a node, and keeps the first that answers as a wartui device. `run` saves that address
to `wartui.toml` as `[device] mac`, and the port's USB serial number as `serial`, so later runs open
only that port. A capture given `--device` saves the named board once it answers, since naming it
for a capture is choosing it. `update-device` over USB saves the device it found and updated, when no
other is remembered.
`status`, `sniff`, `reset`, `power-cycle`, `fan`, `channels`, `sd` and `update-nodes` read it and
save nothing, so questioning a board changes nothing later, and `flash-nodes` never reads it. An
answering board is held for the run: unplug the device to reflash a node, and wartui waits rather
than transmit into it.

Deleting the `mac` and `serial` lines is always safe, costs one slower start, and fixes wartui
opening the wrong board. It also self-corrects: an answering board replaces it, and the remembered board is dropped
if, opened with no other to try, it stays silent, as a reflashed device does. A board merely passed
over in a sweep is kept; being slower than its neighbor proves nothing. With `remember device` off
(settings, or `[device] remember = false`), `run` drops both, saves no device, and sweeps on every
start.

The header's `waiting for device` has five causes; the fault box names it:

- **`link down: could not open …; another program may hold it`**: the port is not ours. Nearly
  always another `wartui`, `screen`, an IDE's serial monitor, or ModemManager holds it.
  ModemManager clears on its own: where it runs, it opens each new CDC-ACM device for a few
  seconds to ask whether it is a modem. `could not open …; unplug the device and plug it back in`
  is any other failure to open it.
- **No fault**: the port opened and the device is not answering, or a program that took no lock on
  the port, such as `cat`, is reading its answers. A P4 that is still booting misses the one
  question; the next attempt asks again.
- **`tried N USB serial ports and none answered as a wartui device`**: no USB serial port plugged
  in answered. The log names each port and why it failed.
- **`no wartui device found: connect its DATA port, or name one with --device PATH`**: plug the
  device's DATA port in, or name a device on another port by its path.
- **``run `wartui update-device`: …``** or **`update wartui: …`**: the device answered, on another
  major or another build ("Reading the node blocks", the footer's faults). It is reached and
  takes nothing but an update or a reset.

With no fault, `wartui reset` reboots a device that still reads what it is sent. A power cycle is
the fallback for a device that answers nothing.

```sh
wartui status                          # exits in 5 s with the reason
wartui reset                           # reboot a device that stopped answering
wartui --log-file wartui.log run
```

**Every node reads `idle`**: the device's scan is stopped, as it is after the device boots, a
clean quit, `wartui scan stop` or `wartui update-nodes`. `run` starts it once the device answers; with no
run attached, `wartui scan start` does.

Beyond the counters, `wartui status` prints what the device reports about its insides:

- **`queue NAME  HIGH/CAPACITY UNIT  dropped N`**, one per queue: the high-water mark since boot
  and what the queue threw away. The device reports `radio-up` (the C6's lines and status for the
  P4), `radio-down` (the P4's records for the C6), `node-down` (the P4's queues of records for its
  nodes: one slot's size, the deepest any slot has been, and every slot's refusals), and
  `host-priority` and `host-bulk` (its two queues of frames for the host).
- **`radio link  …`**: the UART link's packets from the C6 and its error counters at each end;
  the `radio_` counters are the C6's. Every error count means corrupted or lost packets, and one
  bad packet can move more than one count. A C6 restart reads as one `seq_gap`.
- **`host link  uart_errors N`**: polls of the P4's host receive since boot that saw one or more
  line errors or overflows on its UART from the host, plus restarts of that receive. Each is host
  bytes lost or corrupted. An `update-device` run rewinds over any it costs; outside one it
  should stay 0. Each restart also logs its reason, `host UART receive stopped (…)`, `host UART
  receive overflowed` or `host UART reader lost its place …`.
- **`board  …`**: how many nodes the device holds, `10-node device` or `14-node device`, and the slot names it takes, or `no node slots`, beside the fault saying no
  node is driven.
- **`radio  …`**: the C6's address, firmware, reset cause and last phase. After a
  C6 restart under a running P4, `last reset` names the C6's cause too.
- **`fault  …`**: a fault the device reports while `status` waits for its counters, such as the
  P4 updating its radio. One line per report, and the counters follow.
- **`sd card  …`**: the device's microSD card, its size and free space; see "The SD card".
- **`sd log  …`**: the device's log on that card: the setting, then what it is doing; see "The SD
  card".
- **`sd speed  …`**: the card's bus clock setting, `8 MHz` or `20 MHz`; see "The SD card".
- **`channels  …`**: the channels the device holds and splits; see "Choosing channels".
- **`scan  …`**: what the device scans, `stopped`, `wifi` or `wifi + bluetooth`; see "The scan".
- **`bluetooth  …`**: the slot the device gave the Bluetooth scan, by its slot label, or `none`; see
  "Bluetooth".
- **`host  …`**, **`pairing  …`** and **`phones  …`**, and the **`bluetooth host  …`**
  counters: the Bluetooth host link; see "The Bluetooth link".
- **`slots  …`**: the slots the device hears a node in, by their slot labels (`N1 N2 N8`),
  or `none`.
- **`share  N1   21 channels  1,3,5,…`**: one line per node holding a share of the device's plan,
  by slot, with `bluetooth` for the Bluetooth node; `shares  none` while none does, as while the
  scan is stopped. `unswept  …` follows when the device holds channels no node can tune. They come
  from the plan report the device sends behind its counters, and read `shares  not reported` if
  none arrives within a second.

`wartui reset` takes about thirty seconds to fail on a node named by path. The board it is for
answers nothing, so it transmits before anything has identified itself. A node that is not reading
takes one packet and queues the rest, and closing the port waits for them.

`run` never pays this cost. It asks a DATA port every 500 ms until the device answers, since a DATA
port drains whatever it is sent, and any other port with one frame. Once the device has answered, it
sends a status poll whenever 10 s pass without a frame, since the P4 stops writing to a host it has
not heard from in 15 s. Toward a device on another major or build that poll is an `Identify`, the
one frame such a device decodes.

`wartui reset` never sweeps, because a `Reset` sent down the wrong port reboots the wrong board. It
goes to the `--device` board, else the DATA port the device was remembered on, else the only DATA
port plugged in. With several and none known, it asks for `--device` rather than guessing. An
address is matched by asking each DATA port, except the remembered device's own, which goes to its
remembered port unasked; one no DATA port answers with is refused before anything is opened. The
device comes back on the same port, since its DATA port stays on the bus through the reset.

**`--log-file` is the only way to see the transport's own account of a run**: the view owns the
terminal, so without it nothing is logged. It records which port was resolved, whether it opened,
and why a link went down, once per reason, since somebody else's port is retried every 750 ms all
capture. The GPS reader logs searching, its first fix, stale fixes, recovery, and unreadable or
removed receivers on transitions, not every sentence or satellite-count change. Reopening a failed
port does not count as recovery until a valid fix or no-fix report arrives. The log also records each
time the host falls behind the device and when it catches up, with both frames' device stamps. Behind
is 100 ms over USB and 500 ms over Bluetooth, whose connection interval clumps delivery. Every line the
device sends is logged as `device: …`, faults at `warn`, such as `the radio has stopped answering`.
Each node's membership changes are logged once each:

| Message               | When                                                                                                 |
| --------------------- | ---------------------------------------------------------------------------------------------------- |
| `node joined`         | its first heartbeat this run                                                                         |
| `node left the fleet` | its slot goes off the bus (`reason="off bus"`), or 20 s after its last heartbeat (`reason="silent"`) |
| `node returned`       | its first heartbeat after `node left the fleet`                                                      |
| `node restarted`      | its heartbeat counter fell, or its epoch reset                                                       |

A node whose last boot ended in a panic sends the panic's text once it is back on the bus. The host
logs it at `warn` as `node panicked last boot: …`, with its slot, and keeps it as a `node_panic` row.
`wartui sniff` prints it as `PANIC`.

Behind each heartbeat a sweeping node also sends what its radio received on each channel since the
last: frames of any type, beacons, the weakest RSSI and the noise floor. The host keeps a `listen`
row per channel, and `wartui sniff` prints it as `LISTEN`, a `channel:frames/dwells` per channel. A
channel at `0` frames heard nothing at all in those dwells.

`RUST_LOG=debug` adds GPS probe attempts, each retry, undecodable frames, and dropped bulk
commands.

The log never carries the API keys, at any level, so it is safe to attach to a bug report.

### Telling the boards apart

USB-plugged nodes share a vendor and product ID and sit on adjacent device nodes, so a path says
nothing about which board it reaches. `wartui ports` names them:

```
$ wartui ports
/dev/serial/by-id/usb-1a86_USB_Single_Serial_AAAAAAAAAA-if00
  02:00:5E:10:96:C4     wartui device (DATA port)  (1a86:55d3)
/dev/serial/by-id/usb-Espressif_USB_JTAG_serial_debug_unit_02:00:5E:10:9D:24-if00
  02:00:5E:10:9D:24     USB JTAG/serial debug unit  (303a:1001)
```

**A node's USB serial number is its MAC**, so the OS already pairs each node's device node with
its radio's address: nothing opened, no `esp` tool, no reflash. It is also why each board has its
own `by-id` name, built by udev from the serial. Other USB devices carry a manufacturing serial;
one reporting none reads `address not reported` and is named by its socket.

**The device's DATA port is a USB-serial chip, a CH343** (`1a86:55d3`), whose serial number is the
chip's own, not the device's address. So `wartui ports` asks each DATA port, every 500 ms for up to
3 s, and prints the address its `Ready` names: the C6's MAC, or the P4's own MAC when the C6 never
answered. A DATA port that does not answer reads `not answering`, as a blank P4 does, and one
another program holds reads `busy or refused`.

The device is the `wartui device (DATA port)` row, with the address the header shows for the device. A
node is a row whose heartbeats `wartui sniff` attributes to its address. Either name works as
`--device`, as does an address's last one to five octets (two hex digits each) when exactly one
device answers with it. An address names only a device that answers, and a path
is opened as given. `--device 44:C0` is how a device is read off the header. Several matches
are refused with a list, never guessed. Keep the address: a device node moves when the board
re-enumerates and a `by-path` name moves with the cable, but an address moves only with the board.

```sh
wartui --device 02:00:5E:10:44:C0
wartui status --device 44:C0
```

## Building or recovering a device

A device arrives flashed. A new one, or one whose firmware does not start, is set up over its
cables:

1. **The main board**, with `wartui update-device`, its DATA port plugged into the computer. A new
   P4-WIFI6 needs no wiring: wartui sets up both chips, the C6 included ("Setting up a main
   board").
2. **Each node**, with `wartui flash-nodes`, its USB-C port (`N1`…`N14`) plugged into the
   computer ("Flashing the nodes").

After that, every update goes over the DATA cable or Bluetooth ("Updating").

### Setting up a main board

A blank P4 is a DATA port that does not answer. When no device answers, none is remembered and
none is named by address, `update-device` offers to set it up; a `--device` path is the only port
asked, and is offered whenever it is silent. Each silent DATA port is asked `espflash board-info`,
and only one that names an `esp32p4` is offered. Several are refused: name one with
`--device PATH`. A P4 that answers is never set up; it takes the ordinary update. `board-info`
resets the board, `--dry-run` included, and on a P4 holding the loader that reset reruns the
loader.

The prompt names the board by its path and the last two octets of its P4's address, and says the
setup replaces both chips' firmware, takes about two minutes, clears the board's settings and
Bluetooth bonds, and leaves the device known by its C6's address. A terminal is asked `[y/N]`, and
`--first-flash` answers yes; with neither, the run is refused. `--yes` does not answer it.

1. It writes the P4 C6 loader, which pushes the C6 its own loader through ESP-Hosted. Lines
   prefixed `C6` are the C6 loader's.
2. It waits for the loader's verdict: up to 60 s for each line, and 300 s in all. On a C6 with no
   ESP-Hosted, the loader listens 25 s for a C6 loader from an earlier run and relays it to its
   verdict. A C6 with neither is passed over, since it may run the device's radio already. A
   rehearsal stops here: its C6 runs ESP-Hosted again, and nothing more is written.
3. It writes the device firmware's merged image whole.
4. It waits up to 90 s for the device to answer with its C6's address. That address names the
   device from then on, and is saved as a found board is.

The loader comes from `--loader`, else a release's `wartui-p4-c6-loader-esp32p4.bin`, else
`firmware/p4-c6-loader/build.sh`, which needs ESP-IDF v5.5.4 exported
([`firmware/p4-c6-loader`](../../firmware/p4-c6-loader/README.md),
[`firmware/c6-loader`](../../firmware/c6-loader/README.md)). The device firmware comes from
`--firmware-dir`, else a release's, else the checkout. `--image` is refused, since it is app-only.

A failed setup leaves what it reached, and saves nothing:

- **The loader or its verdict fails.** The P4 keeps running the loader, and running
  `update-device` again retries. When the C6 loader itself refused or failed, a rerun does not
  fix it. When the watch timed out, the C6 loader may still be writing: wait a minute first.
- **The C6 never answers.** The P4 runs the device firmware and the C6 holds what the loader left.
  The error says the device is not remembered. The P4 then answers with its own address, so
  running `update-device` again takes the ordinary update and does not retry the setup. To retry
  it, blank the P4 with
  `espflash erase-region --chip esp32p4 --port <P4 port> --non-interactive 0x0 0x10000`, then run
  `update-device --first-flash` when the setup found the board on its own: it offers the one silent
  P4 and remembers it. When you named the board, run `update-device --device PATH --first-flash`;
  a board named that way is not remembered. To remember it, run `wartui update-device` or
  `wartui run` once without `--device` while it is the only P4 attached, or keep naming it.

### By hand

When the setup cannot finish, flash a chip by wire, as its firmware's "First flash" section says:

- **The C6, through the board's header H4**, for a C6 the loader refuses, a setup that failed, or
  a C6 with no ESP-Hosted: [`firmware/p4-radio`](../../firmware/p4-radio/README.md#first-flash).
- **The P4, with espflash over DATA**, for a P4 whose firmware takes no update over its link, or that
  has no second app slot: [`firmware/p4-bridge`](../../firmware/p4-bridge/README.md#first-flash).

The bench record is [`docs/c6-first-flash-findings.md`](../../docs/c6-first-flash-findings.md).

## Building for 32-bit MIPS

The binary cross-builds for 32-bit MIPS Linux on musl, such as an MT7628's 24KEc core. The target
is tier 3, so the build needs:

- the nightly toolchain with `rust-src` (`rustup component add rust-src --toolchain nightly`), to
  build the standard library;
- Zig (CI builds with 0.17.1) and `cargo-zigbuild` (`cargo install cargo-zigbuild`), as the C
  compiler and linker.

```sh
cargo +nightly zigbuild --release -Z build-std=std,panic_abort \
  --target mipsel-unknown-linux-musl -p wartui
```

The result is `target/mipsel-unknown-linux-musl/release/wartui`, one static, stripped file to copy
onto the device. Keep `-p wartui`: a whole-workspace build includes the UniFFI bindings generator,
which needs 64-bit atomics the target lacks. CI builds this on `main`, in the `mips` job of
`.github/workflows/wartui.yml`. On a PR that job builds the Pager app alone.

The Pager app builds the same way with `-p wartui-pager`;
[its manual](../wartui-pager/README.md#installing) packages it as a payload.

The workspace adapts to the target on its own:

| What                      | How                                                         | Why                                                                                                                           |
| ------------------------- | ----------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| libdbus                   | `wartui-desktop` turns on `libdbus-sys`'s `vendored`        | The target has no libdbus to link, so it builds from source                                                                   |
| 64-bit atomics            | `wartui-bridge` and `wartui-core` use `portable-atomic`     | 32-bit MIPS has no `AtomicU64` in std; portable-atomic's is lock-based there                                                  |
| A plain static executable | `.cargo/config.toml` sets `-C relocation-model=static`      | Zig's static-pie fails to link on MIPS when stripped, and unstripped dies with SIGILL at the first thread start               |
| `nusb`, in the Pager app  | The root `Cargo.toml` patches it to a fork with a fix       | nusb 0.2.9's usbfs timer does not compile against rustix's libc backend there                                                 |

A `RUSTFLAGS` in the environment replaces the config's flags rather than adding to them. Include
`-C relocation-model=static` in it.

Zig 0.16 and 0.17.1 both have the static-pie fault.
[`docs/mips-build-findings.md`](../../docs/mips-build-findings.md) has the builds tried on a 24KEc
and what each did, wartui's own included.

On this target the view does not start: `run` stops at `preparing the terminal` with
`Not a tty (os error 25)`. rustix cannot set a terminal's modes on 32-bit MIPS under musl.
The commands that draw no view run. [`docs/pager-findings.md`](../../docs/pager-findings.md) has
the cause and a WiFi Pineapple Pager bench.

## Capture metadata

The capture records the host build and its settings in SQLite metadata:

| Key | Meaning |
|-----|---------|
| `capture.host_version` | Host crate version |
| `capture.host_commit` | Short git hash of the host build |
| `capture.core_version` | Core crate version |
| `capture.release_tag` | Release tag, when the host was built with one |
| `capture.bus_version` | The node-bus version the host understands |
| `capture.rows_write_failed` | Rows lost to failed writes, written as the capture ends, and only when there were any. A disk still full then cannot keep it, nor the capture's end time |
| `capture.rows_queue_dropped` | Rows dropped because the write queue was full, 0 included. Written with `capture.rows_write_failed` and never without it; the two add up to every row lost |
| `capture.recover_deaf` | `true` when the run recalibrates a node deaf on a channel, `false` under `--keep-deaf` |
| `capture.ended_by` | Why wartui ended the capture itself: `low_space` or `disk_full`, written as the capture ends. Absent means unknown: a quit, a closed link, a capture cut off, or a disk still full then |
| `capture.settings.initial` | Initial host settings, normalized by the engine |
| `capture.settings.NNN` | Runtime's first settings snapshot and subsequent changes, in capture order |

Settings include the channels (`pool`), the scan mode (`mode`: `stopped`, `wifi` or `wifi+bluetooth`),
raw recording, positioning configuration, the slot the device gave the Bluetooth scan (`ble_slot`,
by its bus name), the board whose heartbeat last came from that slot (`ble_node`), and the planner (`planner`: `even` or `weighted`)
with its sparse node count (`sparse_nodes`: `auto` or `1` to `4`). The channels, the mode, the slot and
the planner are the ones the device reports, `none` before its first report; the rest are the
host's own. A clean quit leaves
a last row with `mode=stopped`.
None of them says a node adopted anything.

The `assignment` table holds the shares the device's planner reports: a row each time a slot's
share changes, with the slot, the epoch, the channels and whether it is the Bluetooth scan. A
share withdrawn is a row with epoch 0 and no channels. The row's slot is its node. The `node` rows
for that slot, or its `heartbeat` rows, name the board in it. The host sends no assignment, so a
row says what the device gave, and the `heartbeat` rows from that slot carrying that epoch say the
node took it.

The `capture` row's `link` is the link the host used, `usb` or `bluetooth`, and NULL under `--sim`.
Every status the device reports keeps a `bridge_bluetooth` row beside its `bridge_status` row,
over either link: who the device served, its bonds and pairing window, the connected Bluetooth
host's link, and the C6's counters, as `status` prints them (§ "The Bluetooth link"). The `bridge_status` row
also keeps the device's own health: the P4's die temperature, and the C6's die temperature, rail
and heap from its latest report, each NULL with no reading. Its `supply_*` columns keep the
node supply as the device takes it to be: `supply_lost`, the losses since the device
booted, dips included; `supply_lost_at_ms` and `supply_back_at_ms`, the last loss and the last return on
`uptime_ms`'s clock; and `supply_out`, 1 while it is out. All four are NULL on a device with no node
slots, or with node power out of reach.

The initial metadata is committed with capture creation. Runtime settings use zero-padded sequence
keys, so repeated or reversed timestamps cannot overwrite a change. They share the capture's bounded
write queue: sequence gaps and rows not saved mean the history may be incomplete.
The hash doesn't cover uncommitted edits or say which firmware a node ran, and the field is absent
when the build had no git repository.

An absent metadata field means unknown, not a default, in an older compatible capture. There are no
migrations before 1.0. A capture with another schema version is refused: read it with the wartui
build that wrote it, or start a new capture at a different `--db` path to record.
