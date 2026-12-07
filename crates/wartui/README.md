# wartui — the CLI and the view

The clap CLI and the ratatui fleet view. Both are front ends over `wartui-core`, which decides the
fleet's behavior and is tested without a terminal.

This is the operator's manual. The root [`README.md`](../../README.md) is the short version.

## Commands

`run` is the default, so the subcommand can be left off.

| Command        | What it does                                                                          |
|----------------|---------------------------------------------------------------------------------------|
| `run`          | Capture a fleet into the store and watch it live                                      |
| `export`       | Write a capture as gzipped WiGLE CSV files                                            |
| `analyze`      | Summarize a capture and what it lost; see "Analyzing a capture"                       |
| `upload`       | Upload a capture to WDGWars and WiGLE; see "Uploading"                                |
| `sniff`        | Print every record the bridge's nodes send, decoded, a line per sighting              |
| `status`       | Ask the bridge for its counters and uptime                                            |
| `reset`        | Reboot a bridge that has stopped answering                                            |
| `power-cycle`  | Switch one node off and on through the carrier board; see "Power-cycling a node"      |
| `fan`          | Read or set the carrier's lid fan duty; see "The lid fan"                             |
| `pool`         | Read or set the bridge's channel pool; see "The channel pool"                         |
| `scan`         | Start or stop the bridge's scan, or show it; see "The scan"                           |
| `sd`           | Show or format the bridge's microSD card, its log, speed and files; see "The SD card" |
| `sd-log`       | Print the SD card's log files as text; see "Reading the SD log"                       |
| `ports`        | List the Espressif boards and CH343s attached, and the address of each                |
| `flash-fleet`  | Flash node firmware onto every attached board of one chip; see "Flashing the fleet"   |
| `flash-bridge` | Update the P4 bridge's firmware over its link; see "Flashing the bridge"              |
| `ota`          | Update node firmware through the bridge; see "Updating over the air"                  |
| `bluetooth`    | `pair` this PC, `forget` it, or let phones link; see "The Bluetooth link"             |

`sniff` names each record by the slot it came from, as the node blocks do, and each heartbeat by
the node's address. A heartbeat's fields read as `sd-log` prints them (see "Reading the SD log"),
and `--verbose` adds the node's own bus counters under it: the nonzero fault counts since boot, or
`bus clean`, then its longest interrupt handler and DMA settle. It also prints a `# status` line
every 10 s: a connection that has sent nothing for 10 s asks for one, since the P4 stops writing
to a host it has not heard from in 15 s.
wartui and the bridge both know a node by its slot, which every record it sends carries. Its
address comes from its heartbeat. A slot whose heartbeat names another address holds another
board, after a carrier power cycle, and starts afresh.

`run` takes:

| Flag                    | Default     | What it is                                             |
|-------------------------|-------------|--------------------------------------------------------|
| `--db PATH`             | dated       | New file for the capture; an existing one is refused   |
| `--bridge PATH\|MAC`    | detected    | Which board the bridge is, by path, address or `00:08` |
| `--link usb\|bluetooth` | `usb`       | How to reach it; see "The Bluetooth link"              |
| `--lat` `--lon` `--alt` | —           | A fixed test position; the capture is never uploaded   |
| `--gps PATH\|bridge`    | detected    | An NMEA port, or `bridge` for the bridge's alone       |
| `--no-gps`              | off         | Read no receiver, the bridge's included                |
| `--gps-baud N`          | detected    | Line rate of that receiver                             |
| `--gps-max-age S`       | `5`         | How old a fix may be before falling back               |
| `--sim N`               | —           | Run a fake fleet instead of hardware                   |
| `--record-raw`          | off         | Also keep the undecoded bytes of every frame           |
| `--notes TEXT`          | —           | A note about this run, stored with the capture         |
| `--config PATH`         | per-OS path | See "Config file"                                      |

The bridge GPS rate has no flag; it has a settings row and a config key, see "Config file". The channel pool has a command, `wartui pool`,
and a settings row; see "The channel pool". `--log-file PATH` is global; see "When nothing arrives".
`--usb-fd N` is global too; see "Android, in Termux".

### Capture metadata

The capture records the host build and its settings in SQLite metadata:

| Key | Meaning |
|-----|---------|
| `capture.host_version` | Host crate version |
| `capture.host_commit` | Short git hash of the host build |
| `capture.core_version` | Core crate version |
| `capture.release_tag` | Release tag, when the host was built with one |
| `capture.bus_version` | The node-bus version the host understands |
| `capture.settings.initial` | Initial host settings, normalized by the engine |
| `capture.settings.NNN` | Runtime's first settings snapshot and subsequent changes, in capture order |

Settings include the channel pool, the scan mode (`mode`: `stopped`, `wifi` or `wifi+bluetooth`),
raw recording, positioning configuration, the slot the bridge gave the Bluetooth scan (`ble_slot`,
by its bus name), the board whose heartbeat last came from that slot (`ble_node`), and the planner (`planner`: `even` or `weighted`)
with its sparse node count (`sparse_nodes`: `auto` or `1` to `4`). The pool, the mode, the slot and
the planner are the ones the bridge reports, `none` before its first report; the rest are the
host's own. A clean quit leaves
a last row with `mode=stopped`.
None of them says a node adopted anything.

The `assignment` table holds the shares the bridge's planner reports: a row each time a slot's
share changes, with the slot, the epoch, the channels and whether it is the Bluetooth scan. A
share withdrawn is a row with epoch 0 and no channels. The row's slot is its node. The `node` rows
for that slot, or its `heartbeat` rows, name the board in it. The host sends no assignment, so a
row says what the bridge gave, and the `heartbeat` rows from that slot carrying that epoch say the
node took it.

The `capture` row's `link` is the link the host used, `usb` or `bluetooth`, and NULL under `--sim`.
Every bridge status keeps a `bridge_bluetooth` row beside its `bridge_status` row, over either
link: who the bridge served, its bonds and pairing window, the connected Bluetooth host's link,
and the C6's counters, as `status` prints them (§ "The Bluetooth link"). The `bridge_status` row
also keeps the bridge's own health: the P4's die temperature, and the C6's die temperature, rail
and heap from its latest report, each NULL with no reading. Its `supply_*` columns keep the
carrier's node supply as the bridge takes it to be: `supply_lost`, the losses since the bridge
booted; `supply_lost_at_ms` and `supply_back_at_ms`, the last loss and the last return on
`uptime_ms`'s clock; and `supply_out`, 1 while it is out. All four are NULL with no carrier, or
with node power out of reach.

The initial metadata is committed with capture creation. Runtime settings use zero-padded sequence
keys, so repeated or reversed timestamps cannot overwrite a change. They share the bounded store
queue: sequence gaps and store drops mean the history may be incomplete.
The hash doesn't cover uncommitted edits or say which firmware a node ran, and the field is absent
when the build had no git repository.

An absent metadata field means unknown, not a default, in an older compatible capture. There are no
migrations before 1.0. A capture with another schema version is refused: read it with the wartui
build that wrote it, or start a new capture at a different `--db` path to record.

### Exporting

A capture holds one run. Each run names its capture for the second it started:
`wartui-2026-09-18-14-30-07.db`. The date is in ISO order whatever the locale, so captures sort in
the order they were made and `export` can pick the newest. `run` refuses a `--db` that exists rather
than adding to it, so every export, analysis and upload covers exactly one run.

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
store, so it can be re-run after a decoder fix, for last week's run, or during a capture.

**A large export is split**, as an upload is: past 20 MB of CSV it goes in several files of at most
20 MB each, `wartui-2026-09-18-14-30-07-1.csv.gz`, `-2`, and so on, so each file fits both sites'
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
heard, and the capture's span. These totals cover accepted Wi-Fi and BLE sightings, including those
without a position. A capture made with `--sim` or `--lat`/`--lon` still exports, with a warning not
to submit the export anywhere. A sighting whose stored kind is neither Wi-Fi nor BLE is left out,
and a note says how many. Wi-Fi sightings with zero, broadcast or multicast addresses are also left
out and counted in a warning. They remain in the store and count towards the upload cutoff, but not
the totals above. Locally administered unicast Wi-Fi and BLE random addresses remain exportable.
`export`, `analyze` and `upload` also warn about channel-zero Wi-Fi sightings, including those with
invalid addresses: the warning counts can overlap and count sightings, not networks or rows. Channel
zero alone does not exclude a sighting, and BLE channel zero is not counted. Advertised channels
outside the scan pool remain exportable. Wi-Fi sightings of an `excluded-ssids` entry are left out
too, and a note says how many; see "Config file".

`RCOIs` holds a Passpoint access point's roaming consortium identifiers and `MfgrId` a BLE
advertiser's manufacturer identifier, both blank (NULL in the store) when none was offered. A BLE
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
  bridge     1,203,551 frames received  1,300 dropped (0.1%)  1 reboot  host read 1,202,240  11 lost on Bluetooth
  queue      host-bulk  peak 245,760/245,760 bytes  1,300 dropped
  queue      node-down  peak 3,102/4,160 bytes  0 dropped
  radio link 48,210 packets  2 crc_fail  1 uart_errors  4 radio_seq_gap
  host link  bluetooth  1,244 resynced_bytes
  host       147 not stored: 140 retries  7 incompatible  0 store dropped  behind ≥500 ms 31 times (worst 612 ms)  slowest commit 58 ms  queue peak 1,204
  health     under-voltage in 3 samples  throttled in 0  since boot: under-voltage  temp max 71.2 °C  battery min 3.62 V
  batches    212 lost between node and host
  buffer full wifi 18,220  ble 1,203
  loss by node
    N3   batches 12  heartbeats 699  buffer full ble 1,203
    N11  batches 200  heartbeats 2,757  buffer full wifi 18,220  supply drop
```

| Line           | What it counts                                                                  |
|----------------|---------------------------------------------------------------------------------|
| `peak`         | The most sightings in any one second and any one minute, across the fleet       |
| `peak wifi`    | The same for Wi-Fi sightings alone; `peak ble` for BLE                          |
| `peak by node` | The same for each node, by slot label; see below                                |
| `bridge`       | Frames the bridge received, dropped as the host fell behind, and lost on the host's link: `lost on USB`, or `lost on Bluetooth` |
| `queue`        | One of the bridge's queues: the most it held against its size, and its drops    |
| `radio link`   | Packets on the P4–C6 link, and its link errors that are not zero                |
| `host link`    | The link the host used, reads of the P4's host UART that saw line errors or overflows, and the C6's Bluetooth faults that rose: `resynced_bytes`, `dropped_writes`, `unbonded_kicks`, `failed_pairings`. A capture whose bridge never answered has only the link, and `no status reply` |
| `host`         | Frames the host read but did not store, and how the host and its store held up  |
| `health`       | Under-voltage and throttling the Pi firmware reported, temperature, battery     |
| `batches`      | Sighting batches lost between node and host; the footer's `lost`                |
| `buffer full`  | Sightings a full pending buffer refused; most reappear in a later dwell or scan |

`peak by node` and `loss by node`, and the export summary's node list, name a node by its slot
label, one line per slot, in slot order. A capture with no carrier names each slot by its bus name
(`A3`).

`supply drop` on a `loss by node` row means a node's rail reading fell 150 mV or more below its
first in the capture, even if it later recovered. `analyze` prints no figure, and
[Reading the node blocks](#reading-the-node-blocks) says why.

Peak windows slide rather than fall on clock seconds, so a burst astride a second counts once.
They are half-open: a sighting and one exactly a second earlier share no one-second window, so a
steady 1 Hz source reads `1/s`. Every stored sighting counts, including those an export leaves out,
since the figure is what came over the link. Time is the host's arrival time, so a backlog the
bridge replays after a reconnect counts as the burst it was on the link. Where the wall clock steps
back, every window restarts and the `peak` line says how many times `wall clock reversed`; a peak
around the step is a lower bound.

Counts follow the assumptions below; `lost on USB` and `lost on Bluetooth` are approximate, and
include what the bridge received while it did not serve this host: a link that was down, or over
Bluetooth a USB host holding the bridge. The capture's first bridge
reply and first heartbeat per node are baselines, so what was dropped before the capture began
is not counted. `batches` and `bridge` print zeros, since "0 lost" is the answer. So do
`store dropped`, `queue` drops, `host_uart_errors` over USB and, on a Pi, the `health` counts. A `queue` peak is
the most the queue held since the bridge booted, so it can predate the capture. Left out:

- the `peak` lines, when the capture holds no sighting
- `peak wifi` or `peak ble`, when the capture holds no sighting of that kind
- the `bridge` line, when the capture holds no status reply
- `queue` lines, when the bridge reports no queues
- `buffer full` figures that are zero, and the `buffer full` line when all are
- the reboot clause, when the bridge never restarted
- the `lost on USB` or `lost on Bluetooth` clause, when it is zero
- `host_uart_errors` at zero in a capture over Bluetooth, where that UART is not the host's link
- the `oversize (not a node's)` clause, when it is zero. It counts node records longer than any
  node of this build sends, which the bridge dropped and left out of `frames received`
- `host` clauses that are zero, and the `host` and `health` lines when the capture holds no host row
- the `health` line, when nothing could be read; off a Pi it holds the temperature and
  `battery min`, whichever the host has
- the `battery min` clause, when the host has no battery fuel gauge wartui reads: an hwmon
  `battery` or a `power_supply` of type `Battery`

The host records a `host_status` row when the capture starts, every 5 s, and at shutdown. Each
`bridge_status` row records the frames the host had read when the reply arrived. `frames
received` less `dropped` less `host read` is the `lost on` figure, to within the frames queued in the
bridge at the first and last reply, since a reply overtakes them. On the `host` line:

| Clause                 | What it counts                                                                 |
|------------------------|--------------------------------------------------------------------------------|
| `not stored`           | Frames read and deliberately dropped: bus resends, undecodable, incompatible   |
| `store dropped`        | Rows lost because the store's queue was full or a write failed                 |
| `garbled`              | USB frames that failed their checksum while the link was up                    |
| `behind`               | Samples read behind the bridge: from 100 ms over USB, 500 ms over Bluetooth    |
| `slowest commit`       | The slowest batch the store wrote                                              |
| `queue peak`           | The deepest the store's queue got                                              |

`under-voltage` and `throttled` count samples with that bit of `vcgencmd get_throttled` set now;
`since boot` lists what the last sample says happened at any time since the Pi booted.
`battery min` is the lowest voltage the battery's fuel gauge read; its current draw and charge are
stored as `battery_ma` and `battery_pct` for queries but not printed.

`heartbeats` per node is the heartbeats the capture holds. A heartbeat carries no sequence number
of its own, so a lost one is not counted. A restart is the node's sweep counter falling by half its
range or more, which resets the `buffer full` baseline.

### Uploading

`upload` sends a capture to every site it has credentials for: the [WDGWars](https://wdgwars.pl)
leaderboard and [WiGLE](https://wigle.net). `--to` names one site. It builds the same CSV `export`
would, gzipped, into a file per site, each site's in a directory of its own in the system's temp
directory, readable only by you. It deletes each file once it is sent or the upload ends, then the
directory. Each site is sent the file under the capture's name, as
`wartui-2026-09-18-14-30-07.csv.gz`. An upload that is killed leaves its directory,
`wartui-2026-09-18-14-30-07.<number>.upload`, for you to remove.

**A large upload is split.** Past 20 MB of CSV, each site's upload goes as several files of at most
20 MB each, `wartui-2026-09-18-14-30-07-1.csv.gz`, `-2`, and so on, under both sites' limits. Each
part is a separate upload of the sightings after the one before it, so a network heard in two parts
has a row in each. The parts go in order, each once the one before it stands: WDGWars' job ended
or stopped being followed without failing, WiGLE's queued. The first part that fails ends that
site's upload, and its later parts are not sent; a rerun sends what they held.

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
| `--recapture SECONDS` | `3600`, or `5` for WiGLE    | How wide each row's window is; given, it is every site's |
| `--config PATH`       | per-OS path                 | Where to read the settings                               |
| `--yes`, `-y`         | off                         | Upload without asking                                    |
| `--resend`            | off                         | Send everything, not just new                            |

It prints each site's summary under the site's name, led by the sightings and the rows they fold
into, `812,345 sightings, 81,234 rows (deduped)`, with `, in 3 uploads` when it is split. Then come
the same counts as `export`, the CSV's size and its compressed size. Then it asks once for every
site with something to send: `Upload to WDGWars and WiGLE? [y/N]`, or the one site's name. Without a
terminal to ask on, it refuses before building anything unless given `--yes`. A site with no
positioned rows is not sent. A capture made with `--sim` or `--lat`/`--lon` is never uploaded to any
site; `export` warns about such a capture too. Sizes are printed in decimal units.

The sites differ in two ways:

|                | WDGWars                                           | WiGLE                                                                |
|----------------|---------------------------------------------------|----------------------------------------------------------------------|
| Default window | 1 hour: it scores a network once an hour per user | 5 seconds: it places a network from every observation                |
| Once it queues | `upload` polls the job until the import ends      | `upload` records the transaction; wigle.net/uploads shows the result |

A repeat upload sends a site only the sightings stored since its own last upload. An upload to one
site is no cutoff for the other. Each part of a split is an upload of its own. The cutoff is the
last sighting that upload covered, in the order
the capture stored them, so uploading a capture that is still running loses nothing. An upload the
site reports failed does not count. The summary names the site's last upload (`previously`, with
its job or transaction), and `--resend` sends everything again, which a decoder fix needs. `upload`
writes the capture to record each upload, and refuses before sending if it cannot. A network heard
within the recapture width on both sides of the last upload gets a second row, which WDGWars skips
when scoring. A sighting with no position counts as sent once an upload has covered it.

Every site with something to send is sent to, WDGWars first, whatever happened to the other.
WDGWars' jobs are followed before the WiGLE send starts. Each error is printed and names its site.
A split upload prints each part as it goes (`WDGWars upload 2 of 3: sending 18 MB`). Once the site
ends, it prints a line for each part attempted, naming its job or transaction
(`WDGWars upload 1 of 3: job 41 done: imported 1,200, captured 17`), then how many went
(`WDGWars: 2 of 3 uploads sent`). `upload` exits non-zero when some part of a site's upload was not
sent, WDGWars reports any part's import failed, or how any part ended could not be recorded, and
the last line names each such site (`the upload to WiGLE failed`). A rerun is safe: a site that
queued the upload reads as everything uploaded.

#### WDGWars

The site queues the file as a job and imports it later. `upload` prints
`uploaded; WDGWars queued it as job 42`, polls until the import ends, saying each change of state,
then prints the site's counts (`imported`, `captured`, `updated`, and any others). Once the site
has queued the job, the upload has happened, so only a failed import makes the exit non-zero.

| After queuing                                          | What `upload` does                                 |
|--------------------------------------------------------|----------------------------------------------------|
| The import fails                                       | Exits non-zero with the site's reason              |
| A poll errors (network, timeout, 5xx)                  | Says so once per distinct error, and keeps polling |
| A poll redirects to the login page, or answers 401/403 | Stops polling, prints the job's URL, exits zero    |
| The wait runs out                                      | Stops polling, prints the job's URL, exits zero    |

The wait is 30 seconds plus 2 per thousand rows, at most two minutes: about 40 seconds for 5,000
rows and 70 for 20,000. A larger file takes the site longer to import. When it stops early the
import carries on; the job's URL or your profile on wdgwars.pl shows the result. The wait stays
short because someone sits at the terminal for it and nothing needs the result to finish. A wait
that runs out with no answer at all names the last poll's error, so a lost connection reads apart
from a slow import. With `--log-file`, each poll error and how the wait ended (the job, its rows,
the seconds waited, the result and its reason) are logged too, from `upload` and from `u` alike.
Each poll gets 10 seconds; sending the file has no time limit. Before queuing, a refused
key (with the site's reason), a file the site calls too large and any other error status are
reported in plain words and exit non-zero. Redirects are not followed.

#### WiGLE

`upload` posts the file to WiGLE's v3 upload endpoint, `https://api.wigle.net/api/v3/upload`,
signed in with HTTP Basic: the API Name as the user, the API Token as the password. WiGLE's answer
names a transaction, and `upload` prints it:

```text
uploaded; WiGLE queued it as transaction 20261122-00017. Its import carries on; check https://wigle.net/uploads for the result.
```

WiGLE's API names no states for an import, so `upload` does not follow it, and the capture records
the transaction as `queued`. A warning in WiGLE's answer is printed as `WiGLE warns: …`. Sending
the file has no time limit, and redirects are not followed.

| WiGLE answers      | What `upload` says                                                             |
|--------------------|--------------------------------------------------------------------------------|
| 401                | `WiGLE rejected the API name and token`, with WiGLE's message when it sent one |
| 429                | `WiGLE has taken too many uploads today`, with WiGLE's message                 |
| `"success": false` | `WiGLE refused:` and WiGLE's message                                           |
| A redirect         | `WiGLE redirected to` and where                                                |
| Any other status   | `WiGLE answered 400:` and WiGLE's message, or its answer quoted                |

A WiGLE name without a token, or a token without a name, is refused by name
(`WiGLE needs both an API name and an API token; …`), and WDGWars still goes.

#### From the fleet view

`u` uploads the capture `run` is writing to every site with credentials in settings when `u` is
pressed. With none, it shows `no upload credentials; paste a key in settings (c)`. It prepares
every site (`upload: preparing…`), then shows one box:

- With one site, the box is that site's summary, titled ` upload to WDGWars ` or ` upload to WiGLE `.
- With two, it is titled ` upload `, with a compact section per site under the site's name:
  sightings and rows, sizes and the last upload. A site with nothing new or no positioned rows gets one line saying so.
  A site that cannot upload gets `cannot upload; see the footer`, and its reason is on the footer.

`y` sends to every site with something to send (`y upload both` when there are two) and any other
key cancels. The capture keeps running throughout. The footer follows each site on a line of its
own, WDGWars first, and each stays until the next `u`:

| Footer line                                                          | What it means                                |
|----------------------------------------------------------------------|----------------------------------------------|
| `upload: WDGWars sending 1.2 MB`                                     | Sending the file                             |
| `upload: WDGWars 2/3 sending 18 MB`                                  | Sending part 2 of a split upload's 3         |
| `upload: WDGWars job 42 queued`, `… job 42 processing`               | Where the job stands                         |
| `upload: WDGWars job 42 imported 1,204  captured 3`                  | The import ended, with the site's counts     |
| `upload: WDGWars job 42 queued; check wdgwars.pl for the result (…)` | wartui stopped following the job             |
| `upload: WDGWars job 42 failed: …`                                   | The import failed                            |
| `upload: WiGLE sending 655 KB`                                       | Sending the file                             |
| `upload: WiGLE queued as 20261122-00017; see wigle.net/uploads`      | Queued; `; WiGLE warns: …` follows a warning |
| `upload: WiGLE failed: …`, `upload: WDGWars failed: …`               | Refused, or not queued                       |

A split upload's last line says how its first part to fail ended, else its last, then how many
parts went and every job or transaction, so none is lost:
`upload: WDGWars job 43 imported 2; 3 of 3 uploads sent; jobs 41, 42, 43`. A second `u` while
one is under way is refused. Quitting while `u` prepares stops the prepare and waits up to 10 s,
on `upload: stopping…`, for it to delete its files. Quitting abandons an upload still being sent,
and the site queues nothing; one a site already queued is recorded in the capture.

### Config file

`wartui.toml` holds settings an operator wants to stop typing every run:

```toml
excluded-ssids = ["HomeNet", "Pixel 9"]

[bridge]
remember = true
mac = "AA:BB:CC:DD:EE:FF"
serial = "AAAAAAAAAA"
bluetooth-address = "AA:BB:CC:DD:EE:00"
link = "bluetooth"

[gps]
bridge-rate-hz = 5
wait-for-fix = false

[api-keys]
wdgwars = ""
wigle-name = ""
wigle-token = ""
```

| Key                    | Default | What it is                                                                     |
|------------------------|---------|--------------------------------------------------------------------------------|
| `excluded-ssids`       | `[]`    | Wi-Fi networks never captured, matched exactly; see below                      |
| `[bridge] remember`    | on      | Whether wartui remembers the bridge; see "When nothing arrives"                |
| `[bridge] mac`         | —       | The bridge last connected to or flashed, written as `wartui ports` prints it   |
| `[bridge] serial`      | —       | The USB serial number of the CH343 that bridge answered on                     |
| `[bridge] bluetooth-address` | — | Its C6's Bluetooth address, or on macOS the identifier CoreBluetooth gives it    |
| `[bridge] link`        | `usb`   | `usb` or `bluetooth`: how commands reach the bridge; see "The Bluetooth link"  |
| `[gps] bridge-rate-hz` | `5`     | Fixes a second from a bridge's GPS receiver, 1–5; settings' `update rate`      |
| `[gps] wait-for-fix`   | on      | Whether `run` holds the scan until a receiver holds a fix; see "Positions"     |
| `[api-keys] wdgwars`   | `""`    | WDGWars API key; settings writes the empty key so there is a place to paste it |
| `[api-keys] wigle-name` | `""`   | WiGLE API Name, as its account page gives it                                   |
| `[api-keys] wigle-token` | `""`  | WiGLE API Token, as its account page gives it                                  |

wartui refuses to start on an unknown key or table, naming the file and line. A `pool` key or a
`[bluetooth]` table is refused with the command that sets it instead: `wartui pool`, or
`wartui scan start --bluetooth`, since the bridge keeps the pool and picks the Bluetooth node. An out-of-range value,
a malformed `[bridge] mac`, a `mac`, `serial` or `bluetooth-address` beside `remember = false`, or an `excluded-ssids`
entry that is empty, over 32 bytes, or listed twice is refused too, naming the file and key.
`status`, `sniff`, `reset`, `power-cycle`, `fan`, `pool`, `scan`, `sd`, `ota` and `bluetooth` read
only `[bridge]`, and treat a broken file as no bridge remembered, so it cannot stop them.
`bluetooth pair` ignores `link`. `flash-bridge` reads only `[bridge]`, and refuses a broken file,
since it decides which board gets firmware. `flash-fleet` never
reads the file. Settings (`c`) rewrites the whole file on save.
The waiting-for-GPS pop-up's box writes `[gps] wait-for-fix = false` when ticked, and drops the
key when unticked.
`run` writes `[bridge] mac`, `serial` and `bluetooth-address` when the bridge it remembers
changes, and `link` once the bridge answers over it; see "Keyboard commands", "When nothing
arrives" and "The Bluetooth link". `flash-bridge` writes both for a board it found and flashed;
see "Flashing the bridge". When the file is missing, `run` creates it holding only the three
empty `[api-keys]` keys, except under `--sim`. A new file is readable only by its owner.

A Wi-Fi sighting whose SSID equals an `excluded-ssids` entry is dropped before wartui counts or
records it, so it never reaches the capture, the live stream, an export, or an upload. An SSID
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
(`images/<tag>/`) and the bridge GPS receiver's saved databases (`gps-aid/`, see "Positions").

| OS               | State directory                                                                              |
|------------------|----------------------------------------------------------------------------------------------|
| macOS            | `~/Library/Application Support/wartui/`                                                      |
| Linux and others | `$XDG_STATE_HOME/wartui/`, or `~/.local/state/wartui/` when that variable is unset or relative |

`--config PATH` reads another file, for testing and debugging. Every command that reads the file
takes it: `run`, `export`, `analyze`, `upload`, `status`, `sniff`, `reset`, `power-cycle`, `fan`,
`pool`, `scan`, `sd`, `ota`, `flash-bridge`, `bluetooth` and `gps-cold-start`. A named file that is
missing is refused; a missing default file silently means the built-in defaults.

### Benchmarking the store

The hidden `bench` judges a store change on the card it will run from. It drives the simulator
through the engine into a fresh database, drawing nothing, and reports rows, commit times, and, on
Linux, what the kernel and block device wrote.

```sh
wartui bench --db /path/on/the/card/bench.db --fresh --duration 300 --json
```

`--profile drive` (default) is ten nodes at real time; `burst` is fourteen (`plan::MAX_NODES`), the
most a bridge takes. Both scan Wi-Fi and Bluetooth, and the simulated bridge picks the Bluetooth
node as a real one does; the report's `scan` says which mode ran. Every node reports every sweep in the simulated neighborhood, measuring starts
once the fleet holds its assignments, and a run counts only if `idle_node_windows` reads 0.
`--interval` (default 60 s) adds a timeline showing when the card slowed. Each SQLite and batching
setting has a flag, so two settings compare on one binary. The store checkpoints on its own thread
after each commit; `--checkpoint-every MS` spaces those out, and `--inline-checkpoint` puts SQLite's
own back in the commit. [`docs/store-io-findings.md`](../../docs/store-io-findings.md) has the
method and numbers.

### Probing the bridge's GPS receiver

The hidden `gps-cold-start` cold-starts the bridge's receiver, so the next run's first fix starts
from nothing. `--dump` instead polls the receiver's navigation database, prints its frame count
and sizes, then writes it back and counts the receiver's acks. It takes `--bridge`, `--link` and
`--config`, as `power-cycle` does, and saves nothing.

```sh
wartui gps-cold-start
wartui gps-cold-start --dump
```

The hidden `run --no-gps-aid` neither writes a saved database to the receiver nor saves one, so a
cold start then a run measures the unaided first fix (see "Positions").

### Flashing the fleet

`flash-fleet` puts one node image on every attached ESP32-C5, several at once, never on the bridge.
It uses `espflash`, which must be on `PATH`.

```sh
wartui flash-fleet --dry-run     # what would be flashed, and from where
wartui flash-fleet
wartui flash-fleet --skip 02:00:5E:10:44:C0
```

| Flag                    | Default        | What it is                                                                 |
|-------------------------|----------------|----------------------------------------------------------------------------|
| `--skip MAC`            | —              | Leave this board alone; repeatable                                         |
| `--image BIN`           | —              | Flash this merged image rather than building or fetching one               |
| `--firmware-dir DIR`    | the checkout's | Build the image from the node firmware here                                |
| `--jobs N`              | `4`            | How many boards to probe or flash at once                                  |
| `--dry-run`             | off            | Probe and report; build, fetch and flash nothing                           |

**No bridge has to be known.** A P4 bridge's CH343 is told apart by its USB IDs and skipped, so
the run reads no `wartui.toml`. Every attached Espressif native-USB ESP32-C5 that isn't named with `--skip` gets
node firmware, including any other C5 board on the host.

A board is flashed only when all five hold; otherwise it is skipped and listed with the reason:

1. It is native USB Serial/JTAG (`303a:1001`) and reports its address as its serial number. A
   CH343 is skipped with its own reason: it is the P4 bridge's port, which `flash-bridge` updates.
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
does not see it, and does not fail for it, so run `flash-fleet` again until the board's line
shows.

### Flashing the bridge

`flash-bridge` updates the P4 bridge over the link it bridges on: over USB, the Type-C cable to
its CH343, the one its first flash used (`firmware/p4-bridge/README.md` § "First flash"); over
Bluetooth, its C6. It picks the link as every command does: `--link`, else USB for a `--bridge`
path, else `[bridge] link`, else USB. Bluetooth is slower than USB, and an update that fails over
it is recovered over USB ("Over Bluetooth" below).

```sh
wartui flash-bridge --dry-run                       # which board, and the image's source
wartui flash-bridge
wartui flash-bridge --bridge 71:F4
wartui flash-bridge --link bluetooth --bridge 44:C0
```

| Flag                    | Default         | What it is                                                                   |
|-------------------------|-----------------|------------------------------------------------------------------------------|
| `--bridge PATH\|MAC`    | see below       | The P4 bridge to update; `71:F4` works too, and a silent path is set up      |
| `--link usb\|bluetooth` | `[bridge] link` | Which link carries the update; see "Over Bluetooth"                          |
| `--config PATH`         | per-OS path     | Where to read and save the remembered bridge; see "Config file"              |
| `--image BIN`           | —               | Send this app-only image rather than building or fetching one                |
| `--firmware-dir DIR`    | the checkout's  | Build the image from the P4 bridge firmware here                             |
| `--dry-run`             | off             | Report the board, a setup and the sources; write nothing. Resets a silent P4 |
| `--first-flash`         | off             | Set up a blank P4 without asking; see "Setting up a new board"               |
| `--loader BIN`          | —               | The merged P4 C6 loader for a blank P4; a rehearsal one stops after the C6   |

**Over USB, the board is chosen before any image is sent.** Each attached CH343 is asked which
bridge it is, as `wartui ports` asks, and the choice is made among those that answered, from the
first that applies. A node beside the bridge changes nothing.

1. The board `--bridge` names.
2. The bridge remembered in `wartui.toml`, which must answer.
3. With none remembered, the only P4 bridge that answered.

The run is refused when:

- The remembered bridge does not answer, because the bridge present is known not to be it.
- The remembered address is a node's. Name the P4 bridge with `--bridge`.
- `--bridge` matches no P4 bridge that answered, or several. Naming a node is the first of these.
- Several P4 bridges answer and none is known. The refusal lists their addresses; pick one with
  `--bridge`.
- No P4 bridge answers, and no silent CH343 is left to set up ("Setting up a new board" below).

A board found without `--bridge` is saved to `wartui.toml` as the bridge once updated, so `run` and
the next `flash-bridge` open it first; with `remember bridge` off, nothing is saved. A board
named with `--bridge` is not saved, since one flashed by name is often some other device. When the
save fails, the update still succeeds and a line says why.

**Setting up a new board.** A blank P4 is a CH343 that does not answer. When no P4 bridge
answers, none is remembered and none is named by address, `flash-bridge` offers to set it up; a
`--bridge` path is offered whenever its CH343 is silent. Each silent CH343 is asked
`espflash board-info`, and only one that names an `esp32p4` is offered. Several are refused: name
one with `--bridge PATH`. A P4 that answers is never set up; it takes the ordinary update.
`board-info` resets the board, `--dry-run` included, and on a P4 holding the loader that reset
reruns the loader.

The prompt names the board by its path and the last two octets of its P4's address, and says the
setup replaces both chips' firmware, takes about two minutes, clears the board's settings and
Bluetooth bonds, and leaves the bridge known by its C6's address. A terminal is asked `[y/N]`, and
`--first-flash` answers yes; with neither, the run is refused.

1. It writes the P4 C6 loader, which pushes the C6 its own loader through ESP-Hosted. Lines
   prefixed `C6` are the C6 loader's.
2. It waits for the loader's verdict: up to 60 s for each line, and 300 s in all. On a C6 with no
   ESP-Hosted, the loader listens 25 s for a C6 loader from an earlier run and relays it to its
   verdict. A C6 with neither is passed over, since it may run the bridge's radio already. A
   rehearsal stops here: its C6 runs ESP-Hosted again, and nothing more is written.
3. It writes the bridge firmware's merged image whole.
4. It waits up to 90 s for the bridge to answer with its C6's address. That address names the
   bridge from then on, and is saved as a found board is.

The loader comes from `--loader`, else a release's `wartui-p4-c6-loader-esp32p4.bin`, else
`firmware/p4-c6-loader/build.sh`, which needs ESP-IDF v5.5.4 exported
([`firmware/p4-c6-loader`](../../firmware/p4-c6-loader/README.md),
[`firmware/c6-loader`](../../firmware/c6-loader/README.md)). The bridge firmware comes from
`--firmware-dir`, else a release's, else the checkout. `--image` is refused, since it is app-only.

A failed setup leaves what it reached, and saves nothing:

- **The loader or its verdict fails.** The P4 keeps running the loader, and running
  `flash-bridge` again retries. When the C6 loader itself refused or failed, a rerun does not
  fix it. When the watch timed out, the C6 loader may still be writing: wait a minute first.
- **The C6 never answers.** The P4 runs the bridge firmware and the C6 holds what the loader left.
  The error says the bridge is not remembered. The P4 then answers with its own address, so
  running `flash-bridge` again takes the ordinary update and does not retry the setup. To retry
  it, blank the P4 with
  `espflash erase-region --chip esp32p4 --port <P4 port> --non-interactive 0x0 0x10000`, then run
  `flash-bridge --first-flash` when the setup found the board on its own: it offers the one silent
  P4 and remembers it. When you named the board, run `flash-bridge --bridge PATH --first-flash`;
  a board named that way is not remembered. To remember it, run `wartui flash-bridge` or
  `wartui run` once without `--bridge` while it is the only bridge attached, or keep naming it.

The C6's header is the fallback, per `firmware/p4-bridge/README.md` § "First flash". The bench
record is [`docs/c6-first-flash-findings.md`](../../docs/c6-first-flash-findings.md).

The image comes from the same three sources as `flash-fleet`'s, with `firmware/p4-bridge` for
`firmware/node`; a release publishes one under the same
`images/<tag>/`. Nothing is sent unless the image is an app-only image whose header names the
`esp32p4` and whose descriptor names `wartui-p4-bridge-fw`, its checksum and appended SHA-256 hold,
and it fits the P4's app slot of 0x7F0000 bytes, about 7.9 MiB.

The run opens the bridge, checks it answers as a P4 with the chosen address, and sends the image.
The P4 checks it, switches slots and reboots into it on trial. The connection holds through the
reboot, and the run asks the P4 to announce itself every second, since a rebooted P4 says nothing
until it hears a host. It waits up to 120 s for the P4 to come back, and the first frame after the
C6 answers confirms the image. Each announcement names the image the P4 runs and whether it is
still on trial, and the run reads the outcome from them. Each line the bridge repeats with its
announcement is printed once. When the new image carries a new C6 image, the P4 then updates its
C6, and the run prints that progress for up to 30 s. A P4 already running the image is left alone.

**A bridge on another major, or another build of this one, is updated all the same.** Every other
command refuses it ("Another major or build" below), and `flash-bridge` is the fix: its update
travels in the part of the link every build shares, so it first prints what it found,
`runs bridge firmware 1.0.0, newer than wartui 0.1.0; updating it over the frozen core`, then
updates as above. An image that brings the bridge onto another major is judged the same way; the
C6's progress is not printed for it, since this build does not read that bridge's lines. When the
bridge already runs the image being sent, the run fails instead, with `already runs this image`:
sending it again changes nothing, and the remedy is a wartui built from the tree the image came
from, or another image.

A ctrl-c while the image is sent stops the run: it ends the update on the P4, which keeps its
image, prints `stopped before the install; … keeps its image`, and exits 130, as an interrupted
command does. Once `installing` is printed the run goes on to the outcome, since only a host
confirms the new image; a second ctrl-c exits at once. The board prints, by its last two octets:

| Line                                               | Meaning                                                  |
|----------------------------------------------------|----------------------------------------------------------|
| `n%  sending`                                      | The image is on its way                                  |
| `installing; waiting for the bridge to come back`  | The P4 holds the whole image and is rebooting into it    |
| `installed and confirmed`                          | The P4 came back on the new image and confirmed it       |
| `fault  …`                                         | A fault the bridge sent                                  |
| `Info  …`                                          | A line the bridge sent, such as its C6's update progress |
| `already runs this image`                          | Nothing was sent                                         |
| `stopping; ending the bridge's update session`     | A ctrl-c while sending; the run ends                     |
| `installing, so the update runs to its outcome; …` | A ctrl-c after the install; a second one exits           |

The P4 stops its scan as it takes the image, over either link. A run that fails leaves the scan
stopped: `wartui run` or `wartui scan start` starts it again.

The run fails, and the P4 keeps the image it ran, when:

- The P4 came back on its old image: the new one did not boot, and its trial watchdog rolled it
  back on its third boot.
- The link dropped mid-transfer, the P4 restarted into another image, or the P4 could not
  switch to the image it received. Run `flash-bridge` again. A restart of the C6 alone does not
  stop the transfer.
- The P4 does not announce itself within 10 s: another program, such as a running `wartui run`,
  holds the port, or the bridge is still starting. Try again.
- The P4 sends frames that fail this build's frame check, or names no image and does not answer
  the update: it runs firmware from before the frozen core, which takes no update over its link.
  Flash it once by hand, per `firmware/p4-bridge/README.md` § "First flash".
- The P4 refuses the update: it has no second app slot, as on espflash's default partition table.
  Flash it once by hand with its own table.
- The bridge's port stops taking the image: the run says at what percent, then that the port has
  not closed. If the command does not return, unplug and replug the bridge's USB data cable.
  `flash-bridge --link bluetooth` carries the update. A Mac does this behind a dock's chained
  hubs, and not from its own port or through one USB 2.0 hub
  (`docs/p4-host-uart-findings.md` § "A Mac host behind a dock's hub chain").

The run also fails when the P4 came back on the new image and still announces it on trial 3 s
later, or announces that confirming it failed (`could not confirm it`, after the P4's own line
saying why). The image then rolls back unless a host confirms it: run `flash-bridge` again, or any
`wartui` command that opens the bridge.

#### Over Bluetooth

The bridge is the one `--bridge` names, by address, or the one remembered over Bluetooth in
`wartui.toml`; never one a scan merely hears. Nothing is probed, and nothing is saved. With neither,
the run is refused and asks for `--bridge XX:YY`. The run stops the bridge's scan before it sends,
saying so when the bridge does not report it stopped; the P4 boots stopped either way. Toward a
bridge on another major or build it sends no stop: the P4 stops its own scan when it takes the
update.

The P4's reboot resets its C6, which drops the link, and when the new image carries a new C6 image
the C6's update drops it again. The transport reconnects each time, and the run reads the outcome
across the reconnects: it waits up to 180 s for the bridge to come back, then up to 150 s more, long
enough for three trial boots to end in a rollback. It asks the bridge to announce itself as soon as
the link comes back, and every second after. It ends once an announcement says the new image is
confirmed and the link has stayed up 5 s with no restart and no line about the C6's update. An update takes about 80 s over
Bluetooth, against about 20 s over USB, from a PC at a 30 ms connection interval. Besides the lines
above, the board prints:

| Line                                                        | Meaning                                                       |
|-------------------------------------------------------------|---------------------------------------------------------------|
| `the link dropped as the bridge restarts; reconnecting`     | The P4 is rebooting into the image, or its C6 is restarting   |
| `the radio restarted on its bundled image`                  | The C6's update ended and the link came back                  |
| `did not report its scan stopped; updating anyway`          | The bridge did not answer the stop in 2 s                     |

It fails, beside the cases above, when:

- The link drops while the image is sent. The bridge keeps its image; run `flash-bridge` again.
- The bridge comes back on the life it had before the install: `never took the install, and keeps
  its image`. The link dropped before the P4 took the `Install`. Run `flash-bridge` again. A C6
  that restarts alone at that moment reads as a rollback instead.
- The bridge does not come back within 180 s, or comes back on the new image still on trial at
  the end: `no confirm was seen over Bluetooth`, and the image rolls back unless a host confirms
  it.
- Nothing answers over Bluetooth: the same notice `status` gives ("When the Bluetooth link does not
  come up").

A failed update over Bluetooth is recovered over USB: run `flash-bridge --link usb`. Nothing resumes
a partly sent image.

### Updating over the air

`ota` updates the nodes' firmware through the bridge, with no USB cable to them. It reaches the
bridge over the link every command picks ("The Bluetooth link"); over Bluetooth it is slower than
over USB, and a link that drops fails each node's update as a pulled cable does. Over Bluetooth the
bridge is the one `--bridge` names or the one remembered over Bluetooth in `wartui.toml`, never one
a scan merely hears; with neither, the run is refused and asks for `--bridge XX:YY`. It listens for
heartbeats, shows what it would do with each node, asks, then updates every chosen node at once
while it uploads the image into the bridge's node image cache. Nothing else may hold the bridge
meanwhile, so stop `run` first.

```sh
wartui ota                                    # every node heard
wartui ota --node N3 --node N7                # just these two
wartui ota --image wartui-node-app-esp32c5.bin --yes
```

| Flag                    | Default          | What it is                                                    |
|-------------------------|------------------|---------------------------------------------------------------|
| `--bridge PATH\|MAC`    | detected         | The bridge, by path, address or `00:08`                       |
| `--link usb\|bluetooth` | `[bridge] link`  | How to reach it; see "The Bluetooth link"                     |
| `--node SLOT`           | every node heard | A node to update, by the name its node block shows (`N3`)     |
| `--image BIN`           | —                | Send this app-only image, to the nodes of the board it is for |
| `--firmware-dir DIR`    | the checkout's   | Build the image from the node firmware here                   |
| `--listen SECS`         | `6`              | How long to gather heartbeats before choosing                 |
| `--force`               | off              | Also update a node on the image's version, or a newer one     |
| `--yes`, `-y`           | off              | Update without asking                                         |
| `--sim N`               | —                | Update a fake fleet, running an older version, instead        |
| `--config PATH`         | per-OS path      | Where to read the remembered bridge; see "Config file"        |

**The image is app-only**: what one app slot holds, not the merged image `flash-fleet` writes.
Its board and version come from the app descriptor inside it, never from its file name. A merged
image, one built for no node board, or one over 1920 KiB is refused. So is a corrupt one: its
segment checksum and appended SHA-256 are checked as the bootloader checks them, before anything
is sent. Each board gets its own image, from the first source that applies:

- `--image BIN`, sent only to nodes of the board its descriptor names.
- `--firmware-dir DIR`, or the checkout's `firmware/node` when this binary was built from one:
  `cargo build --release`, saved with `espflash save-image` without `--merge`.
- The release this binary was built for: `wartui-node-app-esp32c5.bin`, checked against its
  `SHA256SUMS` and kept under `images/<tag>/` like `flash-fleet`'s.

**The table comes first.** Each node heard, or each one `--node` names, gets a line, by its slot:

```
node     board      version   image     action
N3       esp32c5    0.1.0     0.1.1     update
N7       esp32c5    0.1.1     0.1.1     skip: already 0.1.1
```

A `--node` slot no node heartbeated from during the listen is refused, and so is any `--node` on a
bridge with no carrier board, whose slots have no names. The progress lines name nodes the same
way.

| Action                            | Why                                                                       |
|-----------------------------------|---------------------------------------------------------------------------|
| `update`                          | The image is newer than what the node runs, or `--force`                  |
| `confirm`                         | The node runs the image's version on trial; it is confirmed, not resent   |
| `skip: already 0.1.1`             | The node runs the image's version                                         |
| `skip: older image (use --force)` | The node runs a newer version than the image                              |
| `refuse: no image for <board>`    | `--image` is for another board, or no node firmware is built for this one |

Only the heartbeat's version, board and flags are read, so a node `run` shows as `needs update` is
one `ota` reaches. `ota` and `flash-fleet` update only an ESP32-C5: `ota` refuses any other board,
and `flash-fleet` skips it. Without `--yes`, `ota` asks `[y/N]` before sending anything.

**The image goes to the bridge once**, however many nodes take it, and the `cache` line says how
long that took. It goes beside each node's update request, and no node gets a byte of it before
the bridge has checked its SHA-256.

**Each node then gets a progress line**: how much of the image it holds, the rate, and the phase
(`waiting for the node`, `sending`, `verifying`, `rebooting`, `confirming`). On a terminal the lines
are redrawn in place; otherwise each node gets a line at each phase change. Each ends `done 0.1.1
(confirmed)` or `failed:` with the reason. A node that fails leaves the others updating, and keeps
its old image. A node that reboots mid-transfer is picked up again on its next heartbeat, and the
image starts over from the beginning. Any failure makes the run exit non-zero, and ctrl-c aborts
every node still updating and stops. So does a bridge that loses the image mid-run, by rebooting
or by not hearing the host for 15 s. With `--log-file` and `RUST_LOG=wartui_core=debug`, the log
holds every frame sent, every send result, every status from a node and every phase change, as
`key=value` fields.

**How long it takes.** The upload to the bridge is bounded by its link, about 386 KB/s over
USB, so it takes a few seconds. Over Bluetooth it runs at about 17 KB/s from a PC at a 30 ms
connection interval, so an update of ten nodes takes about a minute and a half in all.
`ota` stops the bridge's scan before it sends anything, so the nodes idle through the update and
stay idle afterwards until a `run` or `wartui scan start` starts it again. Each node's first frame
goes at once to the slot the listen heard it in, and one that has moved since waits for its next
heartbeat, a second away on an idle node. Then every node streams at once, the two buses side by
side. A node waits to write each 4 KB sector, and at each 64 KB block to erase the block first: a
fraction of a second when the slot holds an old image, during which it takes nothing over the bus.
The reboot and confirmation add a few seconds more. A node's first update after a USB flash writes
into a blank slot, so its erases cost less ([`docs/ota-findings.md`](../../docs/ota-findings.md)).

**Trial, confirmation and rollback.** A verified image is switched to at once, and the node
reboots into it on trial: `ota`'s plan table shows `;trial` after its version. The first record
it hears from the bridge confirms it, and `ota` sends one, so `done` means the node heartbeated the
new version with the trial over. A node that boots the new image three times without hearing the
bridge goes back to the old one by itself. A node with no USB cable is never left without a working
image.

A node still on trial is updated like any other: the update's first frame confirms the image it
runs, and the new one goes into its other slot. One on trial on the image's own version, as an
update whose confirmation went unheard leaves it, is only confirmed (`confirm`).

| Failure                                       | What to do                                                                       |
|-----------------------------------------------|----------------------------------------------------------------------------------|
| `the bridge did not take the node image (…)`  | That board's nodes were not updated. `no PSRAM`: PSRAM did not map; else rerun   |
| `the bridge lost the node image; …`           | Run again: nodes it confirmed keep the new image, and the rest start over        |
| `no answer to the update request in 30 s`     | Check `wartui sniff` hears it, and run again; persisting, `flash-fleet` it       |
| `the node refused the update: …`              | Its partition table has no `trial` sector, or its flash failed: `flash-fleet` it |
| `the image is larger than the node's …`       | Build a smaller image; the slot holds 1920 KiB                                   |
| `the node could not write its flash`          | Run again; if it repeats, `flash-fleet` it                                       |
| `the image arrived corrupted …`               | Run again                                                                        |
| `node not answering`                          | It kept dropping the update; move it nearer the bridge, check its power, rerun   |
| `the node could not switch to the new image`  | `flash-fleet` it                                                                 |
| `no heartbeat from the new image within 60 s` | Power-cycle it; after three boots unconfirmed it returns to the old image        |
| `still running …`, `rolled back to …`         | The new image did not run on that node, which is back on the old one             |
| `the new image was never confirmed; …`        | It returns to the old image after three boots; a started scan confirms it        |

### Power-cycling a node

On the carrier board, the bridge switches each node's power, so a hung node comes back without
anyone reaching for it. `p` on a node's block asks first, then switches that node off for a
second and on again. From the shell:

```sh
wartui power-cycle --slot N3              # the name its node block shows
wartui power-cycle --slot N3 --bridge 44:C0
```

It resolves one bridge as `wartui reset` does, and takes `--config PATH` as `status` does. `--slot`
takes the carrier's silk names, `N1` to `N6`, `N10` or `N14`; another name is refused with the
range (`"N7" is not a slot on this carrier-6: name one of N1 to N6`). A bridge with no carrier is
refused before anything is sent. A node with its own USB plugged in stays powered through a cycle.
When the bridge takes the node supply to be lost, it switches every node off and powers them again
one at a time
([`docs/node-bus.md`](../../docs/node-bus.md#on-the-carrier-board)). Otherwise nothing
power-cycles a node on its own. Once it has, `wartui status` prints a `supply` line after `fan`:
`supply     lost 2×, last 1h 3m ago, for 2.1 s`, or `out now` in place of how long it lasted while
no node has answered. The supply is back once a node answers. A loss from before the radio last
restarted has no time on the radio's clock, so the line says `last before radio restart` instead.

The bridge answers once the node is powered again, or says why not:

- `N3 power-cycled`: done.
- `this bridge has no carrier board, so it cannot switch node power`: the bridge found no
  wartui-carrier at boot.
- `N3 was not power-cycled: the carrier's I/O expander did not answer`: the bridge could not reach
  the switch. One that fails at boot is a `fault` in `wartui status` too.

### The lid fan

The carrier has a header for a 4-pin PWM fan, a Noctua NF-A6x15 5V PWM. The bridge keeps its duty,
0 to 100 %, in its own flash and boots into it, so the duty holds across its reboots and with no
host attached; `wartui.toml` holds none. A bridge with nothing stored runs the fan at 100 %, as it
does while it resets. The fan stops at low duty: on the bench it needed 15 % to start from rest,
kept turning down to 10 % once spinning, and stopped at 5 % and 0 %.

```sh
wartui fan                  # the duty and speed now
wartui fan 40               # set 40 %, wait 2 s, then print the duty and the speed at it
wartui fan 40 --bridge 44:C0
```

It resolves one bridge and takes `--config PATH` as `power-cycle` does. A bridge with no carrier
has no fan and is refused. The bridge writes a duty only when it differs from the one it
stored. One it could not save holds until its next reboot, and `wartui fan` prints the bridge's
`fault` line saying so. Setting the same duty again retries the save.

In `run`, settings' `fan` row shows the duty the bridge last reported and steps it by 5 %. `Enter`
sends it only when the row moved; `no fan` means the bridge reported none, and `no bridge` that the
link is down. While the link is up, the header shows the fan after the bridge, as
`fan 40% 1830 rpm`, or `fan 40%` with no reading: in the bridge's first second, and for a second or
two after a duty change, since no reading spans two duties. `wartui status` prints a `fan` line too.

After it, `wartui status` prints the chips the fan cools: `die temp   P4 48 °C · radio 45 °C`, and
`radio rail 3.30 V · heap 64K used 40K free 104K peak`, the C6's 3.3 V rail and its heap in KiB.
The radio reports both every 10 s once its Bluetooth controller is up, and reads
`not reported yet` before that; `—` is a failed reading. A die runs well above the air around it.
Every chip's reading applies its eFuse calibration, as ESP-IDF's driver does: the radio's and each
node's as well as the P4's. Calibrated, the bench radio's reading matched an IR thermometer's, and
the P4's sat within about 3 °C of it (`docs/p4-sd-findings.md` § "The P4's die temperature").

### The SD card

The bridge's board has a microSD slot. `wartui sd` shows the card, and `wartui sd format` formats
it: one FAT32 partition labeled `WARTUI`, laid out as a new card ships. **A format erases
everything on the card**, and the command asks no confirmation, as `power-cycle` does not.
`wartui sd log` reads or sets the SD log setting: whether the bridge logs to the card.
`wartui sd speed` reads or sets the card's bus clock.

```sh
wartui sd                   # the card now; changes nothing
wartui sd format            # erase and format it, then print the card
wartui sd format --bridge 44:C0
wartui sd log               # the log setting, and what the log is doing
wartui sd log off           # stop logging; `on` starts again
wartui sd speed             # the bus clock
wartui sd speed 20          # clock the card at 20 MHz; `8` is the default
```

```
$ wartui sd format
formatting the SD card on bridge 02:00:5E:10:9D:24
SD card formatted
sd card    58.9 of 58.9 GB free
```

The card line reads:

| Line                                 | What it means                                          |
|--------------------------------------|--------------------------------------------------------|
| `53.7 of 58.9 GB free`               | A FAT32 volume, and its free space                     |
| `58.9 GB, FAT32`                     | A FAT32 volume whose free space the bridge cannot read |
| `58.9 GB, not FAT32`                 | A card to format before the bridge can use it          |
| `formatting`                         | A format is running                                    |
| `card error (58.9 GB)`               | The card failed a read or the last format              |
| `no card`                            | The slot is empty                                      |
| `no slot`                            | The bridge drives no card slot                         |

GB here is MiB / 1024. It resolves one bridge and takes `--config PATH` as `scan` does, and `--sim`
as `status` does. A format of a 64 GB card takes a few seconds. The command waits up to 120 s for
the bridge's answer and fails with its words unless the card was formatted:
`no SD card to format`, `the SD card is already being formatted` or `the SD card format failed`.
`wartui status` prints an `sd card` line too.

`wartui sd log on` and `wartui sd log off` set the setting alone, which the bridge keeps across its
reboots; with none stored, it logs. The command reads the setting back and fails with
`the bridge did not take the setting` when the bridge holds the other one. With no state given, it
prints the line and changes nothing:

```
$ wartui sd log
sd log     on · writing LOG/00000007.BIN · 1.2 MB written · 0 dropped · 0 errors · longest step 90 µs
```

The log line reads:

| Line                                | What it means                                                                                                        |
|-------------------------------------|----------------------------------------------------------------------------------------------------------------------|
| `on · writing LOG/00000007.BIN · …` | Logging to that file; bytes written, records dropped, card errors, and the writer's longest stretch without yielding |
| `on · waiting for a card`           | On, with no card the bridge can write to yet                                                                         |
| `on · card full`                    | No room above the reserve, which deleting the old logs cannot restore; every log is kept                             |
| `on · volume refused`               | The card's volume is one the bridge will not write to; format it                                                     |
| `on · stopped after a card error`   | Stopped until the card is reinserted or formatted, or the setting is turned off and on                               |
| `off`                               | The setting is off                                                                                                   |
| `no slot`                           | The bridge drives no card slot                                                                                       |

`wartui status` prints an `sd log` line after `sd card`.

`wartui sd speed 8` and `wartui sd speed 20` set the card's bus clock in MHz, which the bridge keeps
across its reboots; with none stored, it clocks the card at 8 MHz. A change applies at once: the
bridge ends the log's file, identifies the card again at the new clock, and logs on in a new file;
during a format, once it ends. The line shows the setting, not the clock the card runs at: a card
that does not answer at the new clock reads `no card` on the `sd card` line. Pick 20 MHz for a card
that runs clean at it, as the bench card does (`docs/p4-sd-findings.md`); keep 8 MHz for a card that
counts `errors` on the `sd log` line at 20. The command reads the setting back and fails with
`the bridge did not take the setting` when the bridge holds the other one. With no speed given, it
prints the line and changes nothing:

```
$ wartui sd speed
sd speed   8 MHz
```

`wartui status` prints an `sd speed` line after `sd log`, or `no slot` for a bridge with no card
slot.

In `run`, settings' `debug log` and `speed` rows, under `sd card`, set the log and the clock as
`wartui sd log` and `wartui sd speed` do; see "In settings (`c`)". The `format` row below them
shows the card as the bridge reports it, and changes while settings is open. `Enter` on it opens a confirm naming the card's size; `y` sends the
format, and any other key cancels. Settings stays open behind the confirm, its edits kept. The
footer says `formatting the SD card…`, then the bridge's answer when it comes. The row reads:

| Row                    | `Enter`                                     |
|------------------------|---------------------------------------------|
| `53.7 of 58.9 GB free` | Asks to format                              |
| `58.9 GB, not FAT32`   | Asks to format                              |
| `card error`           | Asks to format                              |
| `formatting…`          | Nothing: a format is running                |
| `no card`              | Nothing: the slot is empty                  |
| `no slot`              | Nothing: the bridge drives no card slot     |
| `waiting`              | Nothing: no status from the bridge yet      |
| `no bridge`            | Nothing: the link is down                   |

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

A pull over Bluetooth is much slower than over USB: 8 to 113 KB/s measured on Linux, against about
380 KB/s at most over USB.

`delete` asks no confirmation, as `sd format` does not. It deletes in number order, the open file
last, a line each, then prints the card line. Deleting the open file is allowed: the bridge closes
it and logs on in a new file.

```
$ wartui sd files delete 6
deleted LOG/00000006.BIN
sd card    53.7 of 58.9 GB free
```

A file the bridge could not send or delete, such as one deleted while it was pulled, gets a line
saying why; the rest go on, and the command fails at the end. Numbering restarts past the highest
file left on the card, so after deleting every file, pull into a fresh folder. With the log on,
`delete --all` leaves the new file the log opens; turn the log off first for an empty `LOG/`. The
commands resolve one bridge and take `--config PATH` as `wartui sd` does.

### Reading the SD log

`wartui sd-log` prints the bridge's log as text. It reads the log files off the card, mounted or
copied, and needs no bridge; `wartui sd log` is the setting, and `wartui sd files pull` copies the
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
booted from and whether it is on trial, and why the bridge booted. It ends `panicked last boot`
when the boot before ended in a panic, and `--verbose` prints the panic's text under it. Every
file of that boot repeats it, so count panics by boot (part 0), not by file. The bridge also logs
the text at boot as `last boot panicked: …` lines, and says them to the first host that attaches.
A line per record follows: the P4's uptime, with `Nd ` ahead past a day, the record's kind and
what it says. A frame reads as `wartui sniff` prints it. A `ready` from a bridge on another major
names only its address and version, since the rest of its `Ready` is not read.

| Kind                              | Record                                                                                                  |
|-----------------------------------|---------------------------------------------------------------------------------------------------------|
| `open`                            | The file's first: its format, the card, its free space, the image digest                                |
| `ready`, `status`, `log`, `error` | A frame the bridge sent; `fleet`, `update`, `cache`, `power`, `sd` too                                  |
| `heartbeat`                       | A node's heartbeat, as the bridge forwarded it; see below                                               |
| `panic`                           | The text of a node's last panic, sent once after the reset it caused                                    |
| `node`                            | A node's record on another build's layout: its type and length                                          |
| `status*`                         | A status the log built itself                                                                           |
| `phone →`                         | A command a phone wrote                                                                                 |
| `phone ←`                         | A line the bridge sent a phone, an `answer` or a `stream` line                                          |
| `owner`                           | Who holds the host queue, before and after, and what moved it                                           |
| `dropped`                         | Records the log lost                                                                                    |
| `closed`                          | The file's end: logging turned off, the SD speed changed, a host deleted it, or the next file took over |
| `unreadable`                      | A record that did not decode, its length and why                                                        |

A `status` line ends with the bridge's own chips: the P4's die, then the C6's die, rail and free
heap once the C6 has reported. A `heartbeat` line names the node by slot and address tail, then:

| Field                             | What it is                                                               |
|-----------------------------------|--------------------------------------------------------------------------|
| `#412`                            | The heartbeat counter, from the node's boot                              |
| `e7`                              | The assignment epoch it holds, `e0` for none                             |
| `power_on`                        | Why the node booted                                                      |
| `0.7.0;5g`                        | Its firmware, `;5g` for a 5 GHz radio, `;trial` for an unconfirmed image |
| `3.30 V`, `52 °C`                 | Its 3.3 V rail and die, `—` for a failed reading                         |
| `refused 3/0`                     | Wi-Fi and Bluetooth sightings a full buffer turned away since boot       |
| `heap 61K used 39K free 68K peak` | Its heap in KiB: in use, free, and the most in use since boot            |

`--verbose` prints a node's heartbeat and panic decoded under their lines, the node's bus counters
included.

An unreadable record costs that record alone: reading goes on at the next one. A summary closes
each file: records, unreadable, dropped and the uptime span. Given several files, it prints a total
too, whose time adds each file's span, since files from different boots share no clock. A file
holding nothing reads `no records`. A path that does not exist, or a directory with no log files,
is the command's error.

### The channel pool

The bridge keeps the channel pool in its own flash and boots into it, so the pool holds across its
reboots and with no host attached; `wartui.toml` holds none. Every bridge holds one, carrier or
not, and one with nothing stored holds `all`. "Channel pools" has what each pool covers.

```sh
wartui pool                 # the pool the bridge holds
wartui pool eu              # set EU, then print the pool the bridge reports
wartui pool us --bridge 44:C0
```

It resolves one bridge and takes `--config PATH` as `fan` does. The bridge writes a pool only when
it differs from the one it stored. One it could not save holds until its next reboot, and
`wartui pool` prints the bridge's `fault` line saying so. Setting the same pool again retries the
save.

In `run`, settings' `channels` row shows the pool the bridge last reported. `Enter` sends it only
when the row moved; `no bridge` means the link is down or no status has reported a pool yet, so
there is nothing to send it to. The header shows the pool once the bridge has reported one, and
`wartui status` and `wartui scan` print a `pool` line too, with a `planner` line under it
(`planner    weighted, sparse nodes auto`). The strip's chart draws only that pool's channels.

The bridge picks the node that scans Bluetooth; see "Bluetooth".

### The scan

The bridge plans the fleet and scans with no host attached, so a board can be set scanning for a
drive with nothing on the other end of its cable. It boots stopped, keeps no mode across a reboot,
and scans until told to stop. Wi-Fi is the scan, and `--bluetooth` adds Bluetooth to it; the bridge
picks the node ("Bluetooth").

```sh
wartui scan                     # mode, Bluetooth node, pool, planner, shares; changes nothing
wartui scan start               # scan Wi-Fi
wartui scan start --bluetooth   # scan Wi-Fi, and give one node Bluetooth once two can scan
wartui scan stop                # idle every node
wartui scan start --bridge 44:C0
```

```
$ wartui scan start --bluetooth
starting the wifi and bluetooth scan on bridge 02:00:5E:10:9D:24
scan       wifi + bluetooth
bluetooth  N3
planner    weighted, sparse nodes auto
share      N1   21 channels  1,3,5,7,9,11,13,40,48,56,64,104,112,120,128,136,144,153,161,169,177
share      N2   20 channels  2,4,6,8,10,12,36,44,52,60,100,108,116,124,132,140,149,157,165,173
share      N3   bluetooth
```

It resolves one bridge and takes `--config PATH` as `pool` does, and `--sim` as `status` does. Each
action waits up to 5 s for the bridge to report the change and fails if it does not. `start` then
reads the bridge's reports for 3 s, so nodes joining on their next heartbeat are in the plan it
prints, under a `planner` line naming the deal that cut it. With one node that can scan,
`bluetooth` reads `none yet: it needs two nodes that can scan, and a lone node stays on wifi`; the
bridge gives Bluetooth to a node once a second joins.

`run` holds the bridge's port, so `wartui scan` reaches a bridge only while no `run` is attached.
In `run`, the scan starts on connecting, once a GPS receiver holds a fix (§ "How channels are
assigned"), the settings' `scan bt` row toggles Bluetooth, and quitting stops it.

## Keyboard commands

| Key                    | What it does                                                                 |
|------------------------|------------------------------------------------------------------------------|
| `↑` `↓` / `k` `j`      | Move the cursor by a row of node blocks                                      |
| `←` `→` / `h` `l`      | Move the cursor by one block                                                 |
| `c`                    | Open config (settings)                                                       |
| `g`                    | Show GPS diagnostics: fix and satellites                                     |
| `p`                    | Power-cycle the selected node through the carrier board, after asking        |
| `u`                    | Upload this capture to WDGWars and WiGLE, after asking                       |
| `q` / `Esc` / `ctrl-c` | Quit: stop the bridge's scan and commit the last batch                       |

### While waiting for GPS

| Key                    | What it does                                                     |
|------------------------|------------------------------------------------------------------|
| `Space`                | Tick or untick `skip this wait at every launch`; saved at once   |
| `Enter`                | Start this run's scan without a fix                              |
| `g`                    | Show GPS diagnostics: fix and satellites, as in the fleet view   |
| `q` / `Esc` / `ctrl-c` | Quit: stop the bridge's scan and commit the last batch           |

The waiting-for-GPS pop-up is up from launch until a receiver has held a fix for 2 s, or `Enter`;
see "Positions". Keys other than those above do nothing. `g` opens the GPS modal over it, which
takes every key until `Esc`, `q` or `g` closes it; the pop-up is then back if the run still waits.
`Esc` quits from the pop-up, as in the fleet view, since there is nothing behind it to back out
to. The box is the file's `[gps] wait-for-fix`: ticked, later launches skip the wait. `wait for
gps` in settings turns it back on.

Only `c`, `p`, the pop-up's `Enter` and opening or closing `g` reach the engine, and no key sets
channels; the bridge authors every share.

`u` asks before it sends, sends each site only what is new since its last upload, and leaves the
capture running; see "Uploading".

`p` asks before it power-cycles the selected node, and works on a node that has stopped
heartbeating or never has. A bridge with no carrier refuses it, and so does a
bridge that is not connected, even with the confirm already open. The bridge's answer replaces the
key help for a few seconds; see "Power-cycling a node".

### In settings (`c`)

| Key                 | What it does                                                                                                                                   |
|---------------------|------------------------------------------------------------------------------------------------------------------------------------------------|
| `↑` `↓` / `k` `j`   | Move between rows                                                                                                                              |
| `←` `→` / `h` `l`   | Change the selected row; the channels, scan plan and sd speed wrap, the fan, sparse nodes and update rate stop at their ends                   |
| Type / paste        | On `wdgwars`, `wigle name` or `wigle token`: enter it (`Backspace`, `ctrl-u` clears)                                                           |
| `Enter` / `→` / `l` | On the `excluded ssids` row: open its page                                                                                                     |
| `Enter`             | On the `format` row: ask to format the SD card, then `y` erases and formats it                                                                 |
| `Enter`             | Apply every row; channels, scan plan, sparse nodes, fan, scan bt, wardrive esp, sd debug log and sd speed to the bridge, rest to `wartui.toml` |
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

The rows are `channels`, the pool (`all → eu → us`; see "The channel pool"), the `scan plan`
(`even`, `weighted`; see "Channel pools"), `sparse nodes` (`auto`, 1 to 4; the count `weighted` asks
for), the `fan` (0 to 100 %, by 5; see "The lid fan"), `scan bt` (`off`, `on`; see "Bluetooth"),
`wardrive esp` (`off`, `on`; lets a phone link to the bridge as a WardriveESP board with no pairing;
see "The Bluetooth link"), `remember bridge` (`off`, `on`), `excluded ssids`, under `gps` the
`wait for gps` row (`off`, `on`; from the next launch, see "Positions") and the `update rate` row (1
to 5 Hz; the bridge receiver's fixes a second, at once), the API keys: `wdgwars`, `wigle name` and
`wigle token`, and under `sd card` the `debug log` row (`off`, `on`; whether the bridge logs to its
microSD card) and the `speed` row (`8 MHz`, `20 MHz`; the card's bus clock), then the `format` row,
which formats the card (see "The SD card"). `scan plan` and `sparse nodes` read `no bridge` while
the link is down, and `sparse nodes` reads `even deal` under `even`; neither steps then. `debug log`
and `speed` read `no bridge` while the link is down and `no slot` on a bridge with no card slot, and
do not step. `excluded ssids` shows how many are listed, or `none`, and opens a page that lists
them. While an SSID is being typed there, every letter types, spaces included. `Enter` refuses one
that is empty, over 32 bytes, or already listed, and says why. `Enter` in the list sends it to the
engine, writes `excluded-ssids` and the remembered bridge but none of the rows, and returns to the
rows; edits to the rows stay pending. On a key row, letters type, so `h` `j` `k` `l` `q` neither
move nor close; `↑` and `↓` leave it, and the footer shows the `ctrl-u` tip while the row holds
text. `wigle name` shows in full, cut short with `…` when it is wider than the row. `wdgwars` and
`wigle token` show their last three characters, up to six bullets before them, and from ten
characters their first one to three. `Enter` sends the rows to the engine and writes every row shown
but `channels`, `scan plan`, `sparse nodes`, `fan`, `scan bt`, `wardrive esp`, `debug log` and
`speed` to `excluded-ssids`, `[bridge]`, `[gps]` and `[api-keys]`, whatever was there, and settings
closes. `update rate` goes to the engine only when it moved, which sets the receiver at once;
unmoved, `bridge-rate-hz` stays as the file had it. `channels`, `scan plan`, `sparse nodes`, `fan`,
`scan bt`, `wardrive esp`, `debug log` and `speed` go to the bridge only when their rows moved, and
none is written to `wartui.toml`; `scan plan` and `sparse nodes` go together when either moved. The
bridge keeps `channels`, `scan plan`, `sparse nodes`, `fan`, `wardrive esp`, `debug log` and
`speed`; the run keeps `scan bt` and asks for it again when the bridge reboots. While the bridge
reports the scan stopped, `scan bt` reads `scan stopped` and does not step, since the run starts the
scan once the bridge answers. Before the bridge has reported a scan, it reads `off`, and the run
starts the scan in the mode it holds. If the engine is not accepting commands, nothing is sent or
written, and settings stays open with its edits. The bridge re-cuts the fleet as soon as it takes a
new pool or planner, and sends each node its new share at once. A node empties its dedup ring when
its share changes, and its next heartbeat shows the share held.

## How channels are assigned

**The bridge's planner cuts the pool, and nothing else does.** It deals the pool across every
heartbeating, sniffing node, sends each its share, and reports the plan to the host, which shows
it. It re-cuts when that set changes, the Bluetooth scan moves (§ "Bluetooth"), or the pool, the
planner or its sparse node count changes (§ "Channel pools"). A change to the set waits half a
second for the rest of its group, so nodes that drop off or return together cost one re-cut. The
header shows `4 of 5`: four of the five nodes heard hold a share.

**`run` starts the scan, and a clean quit stops it.** A bridge found stopped starts on Wi-Fi. A
`run` that is killed leaves the fleet scanning. One found scanning, left so by such a run or by
`wartui scan start`, is stopped and started again in its mode, so every node's dedup ring starts
empty. The start waits for a GPS fix (§ "Positions"); a bridge found scanning is still stopped at
once. A reconnect later in the run leaves the
scan alone and takes its mode as the run's. After that, a status naming another mode than the
run's asks for the run's again, and a bridge that reboots mid-run, and so boots stopped, is started
again. The bridge
scans on through host silence until told to stop; `wartui scan` starts and stops it with no run
attached (§ "The scan").

**A share counts once the node's heartbeat says it holds it.** Every heartbeat carries the epoch
the node holds, and a share's `…` goes once it matches. A wide block's `channels` line gives the
share's count, and the line under it as much of the list as fits, because a round-robin share is a
dozen scattered channels, too many for one line.

## Bluetooth

**At most one node scans Bluetooth, none by default, and it is that node's whole job.** The
`scan bt` row in settings asks the bridge to add Bluetooth to the scan, or take it off, and
`wartui scan start --bluetooth` does the same with no run attached. The bridge picks the node: the
highest slot that can scan, kept while that node stays, and none while only one node can scan.
That node's block reads `bluetooth` where its channels would be, since it is dealt no channels, or
`bluetooth…` until its heartbeat says it holds the scan, and its border turns blue. The header
shows `scan wifi +bt N3`, or `scan wifi +bt waiting for a second node` while no node can take it.
`wartui status` prints a `scan` line and a `bluetooth` line naming the node's slot, or `none`.

**It costs a whole node because Wi-Fi and Bluetooth share one 2.4 GHz antenna.** A Bluetooth
controller left free takes it whenever the node is otherwise idle
([`docs/phase-2-findings.md`](../../docs/phase-2-findings.md)), so the node holding the scan sniffs
no Wi-Fi. With nothing else to do, the scan runs **back to back**.

The fleet is one sniffer short, and the pool is re-cut the moment the scan moves: giving it away
grows every other share, taking it back shrinks them.

## Channel pools

The bridge holds the pool: it keeps it in its own flash, boots into it, cuts it, and reports it in
every status. A bridge with nothing stored holds `all`, the default: everything a node can tune, 2.4 GHz
1–13 and all of 5 GHz including UNII-4 (169, 173, 177). A node only parks and reads beacons, so a
pool sets where it listens, never what it emits: the choice is coverage, not legality.

| Pool  | 2.4 GHz | 5 GHz  | Channels |
|-------|---------|--------|----------|
| `all` | 1–13    | 36–177 | 41       |
| `us`  | 1–11    | 36–165 | 36       |
| `eu`  | 1–13    | 36–140 | 32       |

`us` is what the FCC permits: no 12, 13, or UNII-4. `eu` is what ETSI permits: 5 GHz stops at 140,
because 144's twenty megahertz cross the 5725 MHz edge and 149 up is another band. Channel 14 is in
no pool; `esp-radio` cannot reach it.

Set it from settings (`c`) or with `wartui pool`; see "The channel pool".

An assignment's forty-two-bit mask can name any subset, and the bridge deals it with one of two
planners, set from settings (`c`): `scan plan` and `sparse nodes`. The bridge keeps both in its
own flash, as it keeps the pool. A bridge with nothing stored deals `weighted`, with
`sparse nodes` `auto`.

**`even` deals round-robin from one order**: 1, 6 and 11, then the rest of the pool ascending.
Position _k_ of that order goes to sniffing node _k mod n_, so 1, 6 and 11 land on the first
three. They are the busiest channels, so no node carries two of them once three nodes sniff.
Shares differ by at most one channel. Every node carries both bands while each band has a channel
for it. A block split would put one node on all of 2.4 GHz, and losing it would blind the fleet to
that band until the next re-cut landed.

**`weighted` gives the quiet 5 GHz channels to a few sparse nodes**, because those channels take a
large share of the fleet's radio time for few networks. The other nodes sweep shorter and visit the
busy channels more often. The busy channels are all of 2.4 GHz and the ten 5 GHz channels that
yield most: 36, 44, 157, 100, 149, 153, 48, 40, 161 and 112. Every other 5 GHz channel in the
pool is quiet. The deal:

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

A phone linked over the WardriveESP service names its own channels, and its list replaces the pool
for its scan. The bridge deals it with the same planner, so a short list, or one with no quiet
channel, deals as `even` does
([`docs/wardrive-esp.md`](../../docs/wardrive-esp.md) § "How the fleet maps onto one board").

Every fleet change re-cuts the _whole_ fleet. The bridge sends each changed share at once, and
each node's next heartbeat shows it held, so the fleet converges within one heartbeat interval. A
share the cut leaves unchanged is not sent again, so an unchanged fleet is left alone.

**A node can report a channel outside its share.** 2.4 GHz channels are 5 MHz apart but 20 MHz
wide, so a node on 2 hears 1 and 3. A strong access
point is heard well beyond its own channel, and an access point may send copies of its beacon across
its width. A node reports the channel the beacon names when it is a scan-table channel the node
could have heard: any 2.4 GHz channel when parked on 2.4 GHz, or one within 160 MHz on 5 GHz, so a 5
GHz node can report a nearby 5 GHz channel too. Otherwise it reports the channel it was parked on,
which covers vendor gear that names a number off the channel list. About a quarter of access points
reach more than one node. `export` keeps the strongest per recapture window, so this costs only
store rows.

## Positions

Each observation gets the best position available, resolved fresh: GPS, then `--lat`/`--lon`, then
none. The GPS is a receiver named with `--gps PATH`, then the bridge's receiver, then one the host
found, each while its fix is recent. Rows
record which tier answered, so a garage-to-road capture is honest about both. A row's stored source
is `gps`, `static` or `none`. A fourth, `platform`, is a phone's location services, which no
`wartui` command feeds. No record is dropped
for lack of a position, but **WiGLE rejects rows without coordinates**: a capture with none exports
nothing and says how many networks it left out.

- **A bridge with a GPS receiver is the position source while it has a fix.** The P4 bridge reads a
  u-blox receiver on its I2C (GPIO7/GPIO8) and forwards its bytes; see
  [`firmware/p4-bridge/README.md`](../../firmware/p4-bridge/README.md) § "GPS". The host's own search
  stands down while the bridge's receiver is sending sentences, with or without a fix, letting go
  of any port, so `g` shows it finding satellites. The search resumes once the last sentence is
  older than `--gps-max-age`, or the bridge disconnects. After a reconnect it stands down again on
  the first new sentence. A port named with `--gps` is always read, and its fix goes ahead of the
  bridge's. wartui sets the receiver to `[gps] bridge-rate-hz` fixes a second (default 5) on every
  bridge status poll, and at once when settings' `update rate` moves. The receiver sends `GSA` and
  `GSV` only while `g` is open on it, once a second, so its satellites take about a second to show.
  While `g` is closed, the waiting-for-GPS pop-up says `fix` rather than `3D fix`. `g` reports on a port named with `--gps` when there is one. Otherwise it
  reports on the bridge's receiver while it is sending sentences, or when a bridge is connected and
  no host receiver is read or found, and shows `bridge` as its port.
  `wartui sniff --verbose` prints the receiver's raw stream.
- **The bridge's receiver starts warm.** Once it has held a fix for 90 s, and every 10 minutes
  after, `run` asks it for its navigation database (orbits, almanac, satellite health, ionosphere
  and UTC) and keeps it in `gps-aid/` in the state directory, one file per bridge, with the last
  position. A quit saves the position again. At the receiver's next power-up, or when it is plugged
  back in, `run` writes the database back with that position, unless the receiver already holds a
  fix. Orbits under about 4 h old give a near-hot start; older, the almanac and position still give
  a warm one. The time goes too when the host's clock is trusted: macOS and Android are trusted,
  and a Linux host is once an NTP client has synchronized or is disciplining its clock by the
  run's start (`timedatectl`'s `System clock synchronized`, or busybox ntpd's `STA_PLL` on
  OpenWrt). The ask waits while `g` is open or the run waits for a fix, since both have the
  receiver send its sky. The log (`--log-file`) gets a `gps aiding sent` line: messages `sent`,
  `acked` and `refused`, the database's age in `saved_age_s` (negative when the clock that saved
  it ran ahead), and whether the `position` and `time` went. `gps fix held` says `aided=true`
  after one. Another type of receiver on the same bridge refuses the database,
  which the line counts, until it saves its own. `--no-gps` and `--sim` keep no database.
- **`--lat`/`--lon` is for testing only.** WDGWars and WiGLE ban fixed positions, so the capture is
  marked as test data: `upload` refuses it, and `export` warns.
- **A receiver is found without being named.** Each serial port that is not a fleet board is tried
  at 9600, 38400, 4800, then 115200 baud. The first with two checksum-valid sentences is kept.
- **Self-naming ports (`u-blox`, `GPS`, `GNSS`) only go first.** Common pucks sit behind a generic
  USB-to-UART chip that names nothing, so reading the port settles it.
- **The search writes nothing and never opens an Espressif port.** That keeps it clear of the bridge
  search, which transmits into whatever it opens.
- **`--gps PATH` pins one receiver**, when several are attached or the search picks wrong. Baud
  rates are still tried unless `--gps-baud` names one, and one valid sentence settles a named port.
- **`--gps bridge` reads the bridge's receiver only.** No host port is opened or searched, so
  `--gps-baud` is refused with it.
- **`--gps` with `--gps-baud` skips the probe.** Nothing is left to detect, and a terse receiver
  could otherwise be refused for saying too little in one window.
- **`--no-gps` turns the search and the bridge's receiver off; `--sim` turns the search off unless
  `--gps` is given.** A simulated fleet is for working with nothing plugged in, not for opening every
  serial port.
- **Any NMEA 0183 serial receiver works.** `GGA` and `RMC` give the position. Altitude, satellite
  count, and an accuracy estimated from HDOP reach the export. `GSA` and `GSV` are read for `g` only.
- **`g` shows why a receiver will not lock.** The left side has the fix: 2D or 3D, satellites used,
  time, position, speed, the HDOP accuracy estimate (not a measurement), and the port. The right side
  lists each satellite in view with its signal strength and whether the fix uses it. `Esc`, `q` or
  `g` closes it.
- **A named receiver that is missing is a fault; an unfound one is not.** `--gps` asks for a port,
  so its absence is reported as a fault. When neither the host nor the bridge has a receiver, the
  header reads `gps no receiver`. Until the bridge says whether its port has one, it reads
  `gps connecting`.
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
  bridge that reboots later in the run is restarted at once. There is no wait with `--no-gps`,
  with `--lat`/`--lon`, or under `--sim` unless `--gps PATH` names a port. A run whose receiver is
  missing shows `no receiver found` in the pop-up until `Enter`. While it waits, the bridge's
  receiver sends its sky as though the GPS modal were open, and the log (`--log-file`) gets a
  `gps searching` line every 30 s: satellites in view, tracked and used, the best signal, and how
  many are strong (30 dB-Hz and up). The `gps fix held` line that ends the wait gives how long it
  took and the bridge's uptime.
- **The receiver runs on its own thread; nothing blocks on it.** The view comes up at once, and the
  header shows `gps scanning /dev/… @38400`, `gps searching`, `gps ok, 8 sats`, `gps fix is stale`,
  `gps no receiver`, or the port's error. The search keeps running there, so a puck replugged into
  a *different* socket is found under its new name.

## Reading the node blocks

The screen under the header is a strip and a grid of node blocks, one block per node, in slot
order. `←` `→` move the cursor by one block and `↑` `↓` by a row.
A screen too short for every row scrolls the grid, with a scrollbar at its right, and keeps the
selected block in view.

A block is titled by its node's slot, by the carrier's silk name, `N1` up: the node-bus slot its
records come from. `B1` is `N4` on the 6, `N6` on the 10 and `N8` on the 14, and with no carrier a
slot keeps its bus name. A capture stores the bus name. The selected block has a double border.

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

| State          | Meaning                                                                                                                                     |
|----------------|---------------------------------------------------------------------------------------------------------------------------------------------|
| `alive`        | Heartbeating, so it can be given channels                                                                                                   |
| `stale`        | Still being heard, but not heartbeating, so it cannot be given channels                                                                     |
| `off bus`      | The bridge no longer hears its slot on the node bus: it lost power, crashed or was unplugged                                                |
| `starting`     | Seen in the last 10 s, with its first heartbeat still to come; a node's sightings come first at every run start                             |
| `no heartbeat` | Seen, but has never completed a sweep                                                                                                       |
| `needs update` | Runs an older major or minor of the node firmware, so wartui cannot read its frames; update it with `wartui ota`                            |
| `host behind`  | Runs a newer major or minor of the node firmware than this wartui drives; update wartui                                                     |
| `rebooted xN`  | Its heartbeat counter fell, or its epoch went to 0 while it held its slot's share, so it has forgotten it; the bridge sends it again        |

The channel lines' color shows where an assignment stands
([How channels are assigned](#how-channels-are-assigned)):

| Channels         | Meaning                                           |
|------------------|---------------------------------------------------|
| yellow, with `…` | In the bridge's plan, not yet adopted             |
| plain            | Adopted                                           |
| cyan             | The Bluetooth node                                |
| gray `idle`      | No share, because the bridge's scan is stopped    |
| gray `unassigned`| No share while the bridge scans                   |

The line under the grid shows the selected node's slot and chip, its last two address octets, its
firmware and its latest die reading: `N1 C5 57:84  v0.1.0  41 °C`, with `—` for a node that has
sent none or whose read failed. The address reads `—` until the node's first heartbeat. `supply drop` follows it when the node's supply has fallen, and
`lost N` when the node has lost batches. It is the one place the main screen shows a node's
address, which `flash-fleet --skip` and the OS's device names go by. The chip comes from the board
its heartbeats announce, so a node not yet heartbeating shows `—`, and a board this build has no
name for shows `??`.

The strip above the grid is titled by every sighting the capture holds. At its left are the
estimated unique access points and Bluetooth devices, in big digits at every screen size, each
with its count of sightings (`1,204 wifi`, `318 bt`). Only a strip under four rows or 24 columns
prints them as one line of text. At its right is the number of Wi-Fi sightings on each channel,
one bar per channel of the pool the bridge holds, in scan-table order, with a gap between the
2.4 GHz band and each 5 GHz run the pool has. A sighting on a channel outside the pool counts in
the title but has no bar. Before the bridge reports a pool, the chart shows all of `all`. Where
there is room, each channel's number is written downward under its bar, hundreds to ones; on a
narrow screen, one row names each band's first channel, and the last where its label has room
beside the band's. Channel 14 is not charted, since no pool holds it, and neither is Bluetooth,
which has no channel.

The firmware is its version. A node on an older version than this build's adds an arrow and this
build's version: `v0.1.2 ↑v0.1.3`. A different patch is still driven; an older major or minor is
`needs update` and a newer one `host behind`.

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

A `stale`, `off bus`, `no heartbeat`, `needs update`, or `host behind` node is out of
the plan: nothing sent would reach it, it has not yet said what it is, or its frames are not this
build's, so its share might be nobody's. Its state names which, because the fix differs: wait for a heartbeat, find out why heartbeats stopped, check the node's power and seat,
update the node with `ota`, or update wartui. Heartbeats from a `needs update` or `host behind`
node are not counted among the footer's frames from an older firmware. Once its heartbeat has
named its version, its sighting batches are, since none of them is recorded.

`stale` and `no heartbeat` are deliberately distinct from silence and from each other. wartui keeps
two clocks, so a node that streams observations but loses heartbeats doesn't age out and churn the
whole fleet's topology.

**An `alive` node gone quiet is usually fine.** A node reports each address once and holds it back,
so a stationary node falls silent after reporting everything in range. That memory lives on the node
and survives into your next session. A held address is reported again five minutes after it was last
reported, or sooner if heard at least 5 dB louder (10 dB for a Bluetooth device). A reboot, or a
change of share or Bluetooth role, empties it.
`crates/wartui-proto/src/dedup.rs` explains why.

| Header says            | Meaning                                                                  |
|------------------------|--------------------------------------------------------------------------|
| `scan —`               | The bridge has not reported its scan yet                                 |
| `scan stopped`         | Every node idles; the run starts the scan once a receiver holds a fix    |
| `scan wifi`            | Every node in the plan sniffs Wi-Fi                                      |
| `scan wifi +bt N3`     | And the bridge gave N3 the Bluetooth scan                                |
| `scan wifi +bt waiting for a second node` | Bluetooth is asked for, and fewer than two nodes can scan |
| `waiting for nodes`    | No node has heartbeated yet this session                                 |
| `N need update`        | Heard only from nodes on an older minor; `N host behind` for newer ones  |
| `all nodes silent`     | Nodes were seen, but none is heartbeating now                            |
| `N alive, none usable` | Heartbeating, but none can be assigned channels; the node blocks say why |

The footer shows faults only once they happen, so a clean run has a clean footer:

- **``run `wartui flash-bridge`: bridge firmware 0.0.9 is older than wartui 0.1.0, which only
  updates or resets it``**, first and in place of `link down`: the bridge runs another major. The
  two share only the part of the link that names, updates and resets the bridge, so no capture
  runs and no scan starts until it is updated. **`update wartui: …`** says the bridge's major is
  the newer one. **``run `wartui flash-bridge` to put this build's firmware on the bridge: …``** is a
  bridge on this major whose announcement this build cannot read: another build of the same
  version, one that changed a message without the version bump. Any other command refuses such a
  bridge with the same line.
- **`update wartui: bridge 0.2.0 is newer than wartui 0.1.0`**, a line of its own below the
  totals: the bridge runs another minor. Not a fault: the capture runs, and the older end lacks
  only what the other's minor added, which an update brings. **`flash-bridge: bridge 0.1.0 is
  older than wartui 0.2.0`** is the other way round.
- **`lost N`**: whole batches missing between node and host, summed over the fleet, from gaps in
  each batch's sequence number. It appears once any node loses one, and each node's own count is
  its block's `lost` line. A sequence advances only when the P4 acknowledges a batch, so a gap is
  lost after the P4 took it, in its queue or on USB, not on the node bus. A batch is up to about a
  dozen access points, hidden until the node's five-minute refresh. Each gap is a `batch_gap` row;
  summing its `lost` per node gives that node's share of the total. A gap after a batch replayed
  from the bridge's backlog is not counted, because those batches were dropped while no host was
  reading.
- **`dup N`**: batches dropped as identical to the previous one (same `seq`, same bytes, within
  2 s), the node bus resending a batch whose ack the node did not see. The first copy was
  recorded, so nothing is lost and `dup` never overlaps `lost`. A repeat 2 s or more later is
  recorded normally.
- **`buffer full wifi N  ble M`**: a line below the totals, counting distinct networks and
  advertisers a node heard but had no room for in that dwell or scan, fleet-wide, this session. It
  appears when a count passes zero, omits a kind still at zero, and stays. Not a fault: an address
  turned away is not held back, so the next pass reports it; only one never heard again is lost.
  A steadily growing count means a buffer too small for the area.
- **`garbled N`**: USB frames from the bridge the host could not decode: the framing or the
  checksum failed, or the frame was cut short. What arrives before the bridge's first `Ready` is
  not counted: it is left over from before the connection. A bridge on another major is not
  counted here: its messages are skipped unread. A few after a bridge reset are its bootloader's
  log and the half-frame the host caught while the framing resynchronized, which it does on its
  own. A count that climbs by the second is the host's USB
  path mangling the bridge's longer bursts: a Raspberry Pi 5 or CM5 does it to the GPS batches and
  the 5 s log burst whenever the bridge is plugged straight into the Pi, and a USB 2.0 hub between
  them stops it (`docs/p4-host-uart-findings.md` § "A Pi 5 host corrupts long bursts"). Sighting
  batches are usually too short to be hit, but a full one from a dense area is as long as the GPS
  batches that fail, and a batch that fails is a `lost` batch, so a Pi host needs the hub for every
  drive. With `--log-file` and
  `RUST_LOG=wartui_bridge=debug`, each one is logged as `undecodable frame` with its cause, its
  length, its place in the `read()` that delivered it, and its bytes as hex, which is what tells a
  truncated frame from a merged or reordered one.
- **`pool All: 169-177 unswept, no node can tune them`**: channels of the pool the bridge's plan
  gives no node, because none in the plan can tune them, such as 5 GHz with only 2.4 GHz nodes.
  `wartui status` and `wartui scan` print them as `unswept`.
- **`N frames from an older firmware — update`**: a fleet mid-upgrade, speaking a wire format this
  host does not, so it appears only here.
- **`bridge dropped`**: frames lost since this host attached. `wartui status` reports the total
  since the bridge booted, which is large and harmless on a bridge left powered with nothing
  listening. Every status reply is kept as a `bridge_status` row, with its since-boot counts and
  radio link counters, and a `bridge_queue` row per queue it reported.
- **`fan stopped at 40%: unplugged or stalled`**: the bridge read no tach pulse over a whole second
  at 20 % or more, where the fan always turns. Check the fan header. Below 20 % nothing is raised,
  since the fan may stop there by design.
- **`N3 restarted: brownout`**, with `(×3)` after repeats: a node restarted during the run for a
  fault, and the line stays for the run. `brownout` means check that node's supply; `software`, `watchdog` or `lockup` is the
  firmware; `unknown` is a cause this build cannot name. A power-on or a reset over USB is not
  shown.

## The Bluetooth link

**`--link bluetooth` reaches the bridge through its C6 instead of its CH343.** `run`, `status`,
`sniff`, `reset`, `power-cycle`, `fan`, `pool`, `scan`, `sd`, `flash-bridge`, `ota`, `bluetooth forget`
and `bluetooth wardrive-esp` take it. `[bridge] link = "bluetooth"` makes it the default, and `run` saves the link it connected
over there. A `--bridge` path is always USB, and `--link bluetooth` refuses one. Updates over
Bluetooth are slower than over USB, and one that fails is recovered over USB ("Flashing the
bridge"). Nothing scans for Bluetooth unless the link is Bluetooth. Every
command lets the bridge go before it exits, ctrl-c included, so the bridge never keeps serving a
PC that has gone. So a Bluetooth command takes about 3 s, 2 s of it BlueZ's own disconnect at
exit.

A Linux build links the system's libdbus, so building needs its headers: `dbus-devel` on Fedora,
`libdbus-1-dev` on Debian and Ubuntu.

**wartui finds the bridge by the id it advertises, its last two octets.** The name the OS's
Bluetooth settings show, `wartui XX:YY`, is a label and matched by nothing. `--bridge XX:YY`, or
the whole address, names the same board over either link, and no other bridge is taken. Without
one, wartui connects straight to the Bluetooth address it remembers, and otherwise scans for 12 s
and takes the one bridge it hears; several are refused. A remembered bridge that does not answer
is tried once that way: after that wartui scans, takes the remembered bridge when it hears it, and
another only while it does not. Once a bridge has answered, the run stays with it. `reset` never
scans for an unnamed bridge: it needs `--bridge` or a remembered Bluetooth address, and sends its
`Reset` once the bridge has announced itself.

**The PC pairs with the bridge once, with `wartui bluetooth pair`.** The bridge serves only a
paired, encrypted host. An unpaired PC is refused with `the bridge XX:YY refused this PC over
Bluetooth because they are not paired`, or, when the bridge only drops it about 10 s in, `the
bridge XX:YY dropped this PC over Bluetooth before serving it`. A P4 reset or a weak signal at that
moment reads the same, so the second is no proof. BlueZ never pairs on its own, so on Linux `pair`
does it:

```sh
wartui bluetooth pair                 # the bridge on USB, else the remembered one, else the one heard
wartui bluetooth pair --bridge 44:C0
```

1. **It opens the pairing window.** A bridge lets a new host pair only inside its window: 120 s
   after it powers up, while it holds no bond, and 120 s after a host on USB opens it. When the
   bridge answers on USB, `pair` opens it there. Otherwise, pair within 120 s of powering the
   bridge up.
2. **It scans for the bridge's id and pairs through BlueZ.** The pairing is Just Works: nothing to
   type, nothing to confirm.
3. **It proves the bond.** It connects once and asks the bridge whether this PC is encrypted and
   bonded, then prints `wartui XX:YY paired and bonded, N bonds stored`, naming the bridge as it
   advertises, or `bridge XX:YY` when the OS heard no name. Over USB first, the bridge serves it
   15 s after the USB link goes quiet.

A PC BlueZ already lists as paired is checked first. When the bridge refuses it as not paired,
`pair` removes the pairing and pairs again, since BlueZ never does. A pairing the bridge refuses is
removed too, and the run fails: `its pairing window is most likely closed` names both fixes, the
USB cable or a power cycle. A bridge that only drops this PC, or does not serve it within 40 s,
proves nothing about the bond: `pair` removes nothing, says `A USB host may hold the bridge`, and
asks for another try. When the bridge has forgotten this PC, `pair --fresh` removes this PC's
pairing first and pairs again; on other OSes, remove it in the system's Bluetooth settings. `pair` saves nothing to `wartui.toml`; the next `run --link bluetooth`
remembers the bridge. On other OSes `pair` opens the window and stops: the OS pairs on the first
`--link bluetooth` connection inside it.

**On macOS that connection raises a pairing dialog; click Connect.** About 3 s after it connects,
a few seconds into the command, the command says so:

```
pairing: click Connect if macOS shows a dialog for XX:YY
```

It waits up to 30 s for the click, so one command pairs and is served: run `wartui bluetooth pair`
over USB, then `wartui status --link bluetooth`. Once the click lands, the command prints
`waiting for XX:YY to answer`, and `run` shows it as its footer line until the bridge answers. A
dialog left unclicked ends with the bridge dropping the Mac 30 s after it connected, as `refused
this PC over Bluetooth because they are not paired`: run the command again inside the window, and
click. A bonded Mac sees no dialog and no notice. A Mac that still holds a bond the bridge has
dropped cannot connect at all, and reads `could not connect to XX:YY in 10s, though it
advertises`, a message that names the fix: forget the bridge in System Settings → Bluetooth, then
pair again inside the window. Every disconnect on macOS logs `Shouldn't get anything but Ok!` from
btleplug at error level; it is harmless.

**On Android, in the terminal app, that connection raises Android's pairing request; accept it.**
Run `wartui bluetooth pair` with the bridge on the phone's USB port, then
`wartui status --link bluetooth` ("Android, in the terminal app"). A phone that still holds a
bond the bridge has dropped forgets the bridge in Settings → Connected devices, then pairs again
inside the window. In Termux `pair` opens the window and no more: a terminal there has no
Bluetooth to connect with.

On a desktop with a Bluetooth agent, the first `--link bluetooth` connection inside the pairing
window may raise the desktop's own pairing prompt. Accepting it pairs the PC. `wartui bluetooth
pair` needs no click.

**`wartui bluetooth forget` clears every bond the bridge keeps.** It sends that over `--link`, USB
by default, removes the bridge from BlueZ on Linux, and says what it costs: every other host that
paired with the bridge keeps a bond the bridge dropped, and cannot connect until it forgets the
bridge too, in its own Bluetooth settings, and pairs again. A Bluetooth host connected when the
bonds clear is disconnected, this PC too when `forget` runs over Bluetooth. With no bond, the
bridge's window stays open until a host pairs. `forget` saves nothing to `wartui.toml` either.

**`wartui bluetooth wardrive-esp on` lets a phone app read the bridge as a WardriveESP board,**
with no pairing. `off` stops it, and no word prints the setting. The bridge keeps it, off by
default, so a bridge set once serves a phone with no wartui host attached. The settings'
`wardrive esp` row sets it too. [`docs/wardrive-esp.md`](../../docs/wardrive-esp.md) says what the
app is sent.

```sh
wartui bluetooth wardrive-esp        # the setting now
wartui bluetooth wardrive-esp on
```

- **It is open.** While it is on, any phone in range can link, hold the bridge's one Bluetooth
  connection, and start or stop the scan.
- **The phone is the host.** It starts the scan when it links and stops it when it lets go. It
  reads Wi-Fi, or Bluetooth after the app's `bt on`, which one node scans. No capture is written:
  wartui's store sees none of it.
- **USB takes the bridge from a phone**, as from a Bluetooth host. Any `wartui` command over USB
  but `ports` drops the phone, and the app links again by itself 15 s after USB goes quiet.
- **A linked phone keeps a Bluetooth wartui host out**, and the reverse: the bridge takes one
  Bluetooth connection.
- **A phone that has linked to the bridge looks for it** whenever its Bluetooth is on, with the
  app closed too, at the address the WardriveESP service advertises from. With the setting off,
  or while USB holds the bridge, nothing advertises there and it cannot connect. With the setting
  on it connects, asks for nothing, and is dropped after 3 s. The WardriveESP service then rests,
  5 s at first and up to 30 s, while the wartui link stays reachable. An app opened during a rest
  links when the rest ends.

**The view's header names the host link** after the bridge, as `wartui status` names it, and
apart from `bluetooth`, the node that scans Bluetooth. The link's details are from the bridge's
latest status, and show only while the link is up:

| Header                                        | Meaning                                                              |
|-----------------------------------------------|----------------------------------------------------------------------|
| `bridge 44:C0, fw v0.4.0 — host usb, link up` | The run reaches the bridge over USB                                  |
| `… — host usb; Bluetooth waits, link up`      | A paired Bluetooth host is connected to the C6 and waits while this run holds the bridge: why a phone goes unserved |
| `… — host bluetooth, MTU 182, link up`        | The run reaches the bridge over Bluetooth, and its link: below MTU 182 it is slower. The bridge serves only an encrypted, bonded host, so the header does not repeat it |
| `waiting for bridge — host bluetooth`         | No bridge has answered over Bluetooth yet                            |

**`status` shows the Bluetooth host link.** Its labels are apart from `bluetooth`, the node that
scans Bluetooth:

| Line                                                                     | Meaning                                                         |
|--------------------------------------------------------------------------|-----------------------------------------------------------------|
| `host  usb`                                                              | Who the bridge serves: `none`, `usb` or `bluetooth`             |
| `host  bluetooth, encrypted and bonded, MTU 182, 2M PHY, 30 ms interval` | A Bluetooth host holds the bridge, and its link                 |
| `host  usb; a Bluetooth host is connected, …`                            | A Bluetooth host waits while USB holds the bridge, or is not let in: `not bonded` is one it refuses, a phone among them |
| `pairing  closed, 2 bonds stored`                                        | The window, `open for N s more` or `open until a host pairs`, and the bonds |
| `phones  wardrive esp on`                                                | Whether phones may link: `on` or `off` (`bluetooth wardrive-esp`) |
| `bluetooth host  pairings 1  failed_pairings 0  unbonded_kicks 0  …`     | The C6's counts since it booted: pairings that bonded and that failed, hosts dropped for holding no bond (a cleared one included) or for asking nothing after connecting, the last disconnect's HCI reason, stream bytes lost on the way to the C6 (`resynced_bytes`), and host writes dropped for a full queue |

**One host at a time.** USB wins: a USB frame takes the bridge from a Bluetooth host, as
`flash-bridge` over USB does. The Bluetooth host stays connected and waits. The bridge hands it back 15 s
after USB falls silent, and the view reconnects without being asked. Meanwhile the view's border
is red and its footer says, plain rather than in the fault box, since nothing is broken:

```
  link down: the USB host took the bridge; back 15 s after USB goes quiet
```

`sniff` prints `# link down: the USB host took the bridge`, then `# bridge …, firmware …` once the
bridge hands it back. The pairing notice is a plain footer line of its own too, while the OS's
dialog waits on the operator, and `sniff` prints it as `# pairing: …`. After the click and until
the bridge answers, the footer and `sniff` show `waiting for XX:YY to answer` the same way. A
Bluetooth connection with no answer after 20 s logs that a USB host may hold the bridge, and keeps
waiting. `wartui ports` and `--bridge` lookups over USB never take the bridge from a Bluetooth
host.

**A host other than wartui ends each write group with a write request**, and writes the rest
without response. A group is the frames the host has queued together, cut into writes, at most 7
of them: the C6 queues 8 writes and silently drops the rest, and its answer paces the host. **The
bridge serves an ATT MTU of 182**, so the host's Bluetooth stack keeps every write to 179 value
bytes and the application has nothing to do. On Android, ask for an MTU to write more than the
default of 23 allows.

**A paired host that connects and does not subscribe is dropped after 30 s**, so a phone's
background link cannot hold the bridge's one connection. wartui subscribes within a second or two.

**When the Bluetooth link does not come up**, the reason names the fix. A one-shot command such as
`status` keeps waiting through a failed try, since the transport tries again a second later, and
names the last one when its wait runs out:

| Says                                                                  | Do                                                                   |
|-----------------------------------------------------------------------|----------------------------------------------------------------------|
| `no Bluetooth adapter is available`                                   | Turn the PC's Bluetooth on, and check its Bluetooth service runs     |
| `bridge XX:YY did not advertise over Bluetooth in 12s`, or `no bridge advertised` | Power the bridge, and come closer. Another host, or a linked phone, may hold the bridge's one connection: USB takes it from a phone |
| `could not connect to XX:YY in 10s`                                   | Power the bridge, and come closer: a paired bridge is tried even when it is not heard. Another host, or a linked phone, may hold the bridge's one connection: USB takes it from a phone |
| `could not connect to XX:YY in 10s, though it advertises`             | On a Mac. Come closer. If the bridge dropped this Mac's bond, as after `forget`, forget the bridge in System Settings → Bluetooth, then pair again inside the pairing window |
| `several bridges advertise over Bluetooth`                            | Name one: `--bridge XX:YY`                                           |
| `refused this PC over Bluetooth because they are not paired`          | `wartui bluetooth pair`; after `forget`, or a bridge that forgot this PC, `pair --fresh` |
| `dropped this PC over Bluetooth before serving it`                    | Try again: an unpaired PC, a P4 reset and a weak signal read the same. Then `pair` |
| `nothing has identified itself as a bridge … over Bluetooth after …`  | A USB host holds the bridge, or it is starting. Quit the USB program, or wait 15 s after it goes quiet. When this PC is not paired with the bridge, the message says so first: `wartui bluetooth pair`. When BlueZ holds a pairing the bridge may have forgotten, it says so: `wartui bluetooth pair --fresh` |
| `link down: the USB host took the bridge`                             | Nothing: the bridge comes back 15 s after USB goes quiet             |
| `pairing: click Connect if macOS shows a dialog for XX:YY`            | Click Connect within 30 s of connecting, inside the pairing window   |
| `waiting for XX:YY to answer`                                         | Nothing: the bridge answers at once, or 15 s after a USB host goes quiet |
| `no answer after waiting on the OS's pairing dialog`                  | Run the command again, inside the pairing window                     |
| `the bridge did not answer after the pairing`                         | Quit the USB program, or wait 15 s after it goes quiet, then run the command again |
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

**wartui finds the bridge by asking.** It opens each attached CH343 in turn, and never a node, and
keeps the first that answers the link protocol. `run` saves that address to `wartui.toml` as
`[bridge] mac`, and the CH343's serial number as `serial`, so later runs open only that port. A
capture given `--bridge` saves the named board once it answers, since naming it for a capture is
choosing it. `flash-bridge` over USB saves the board it found and flashed. `status`, `sniff`, `reset`,
`power-cycle`, `fan`, `pool`, `sd` and `ota` read it and save nothing, so questioning a board
changes nothing later, and `flash-fleet` never reads it. An answering board is held for the run:
unplug the bridge to reflash a node, and wartui waits rather than transmit into it.

Deleting the `mac` and `serial` lines is always safe, costs one slower start, and fixes wartui
opening the wrong board. It also self-corrects: an answering board replaces it, and the remembered board is dropped
if, opened with no other to try, it stays silent, as a reflashed bridge does. A board merely passed
over in a sweep is kept; being slower than its neighbor proves nothing. With `remember bridge` off
(settings, or `[bridge] remember = false`), `run` drops both, saves no bridge, and sweeps on every
start.

The header's `waiting for bridge` has five causes; the fault box names it:

- **`link down: could not open …`**: the port is not ours. Nearly always another `wartui`, `screen`,
  an IDE's serial monitor, or ModemManager holds it. ModemManager clears on its own: where it runs,
  it opens each new CDC-ACM device for a few seconds to ask whether it is a modem.
- **No fault**: the port opened and the bridge is not answering, or a program that took no lock on
  the port, such as `cat`, is reading its answers. A P4 that is still booting misses the one
  question; the next attempt asks again.
- **`swept N boards and none answered`**: no attached CH343 answered.
- **`no bridge found, as no CH343 is attached`**: attach the bridge, or name a bridge on another
  port with `--bridge PATH`.
- **``run `wartui flash-bridge`: …``** or **`update wartui: …`**: the bridge answered, on another
  major or another build ("Reading the node blocks", the footer's faults). It is reached and
  takes nothing but an update or a reset.

With no fault, `wartui reset` reboots a bridge that still reads what it is sent. A power cycle is
the fallback for a bridge that answers nothing.

```sh
wartui status                          # exits in 5 s with the reason
wartui reset                           # reboot a bridge that stopped answering
wartui --log-file wartui.log run
```

**Every node reads `idle`**: the bridge's scan is stopped, as it is after the bridge boots, a
clean quit, `wartui scan stop` or `wartui ota`. `run` starts it once the bridge answers; with no
run attached, `wartui scan start` does.

Beyond the counters, `wartui status` prints what the bridge reports about its insides:

- **`queue NAME  HIGH/CAPACITY UNIT  dropped N`**, one per queue: the high-water mark since boot
  and what the queue threw away. The bridge reports `radio-up` (the C6's lines and status for the
  P4), `radio-down` (the P4's records for the C6), `node-down` (the P4's queues of records for its
  nodes: one slot's size, the deepest any slot has been, and every slot's refusals), and
  `host-priority` and `host-bulk` (its two queues of frames for the host).
- **`radio link  …`**: the UART link's packets from the C6 and its error counters at each end;
  the `radio_` counters are the C6's. Every error count means corrupted or lost packets, and one
  bad packet can move more than one count. A C6 restart reads as one `seq_gap`.
- **`host link  uart_errors N`**: polls of the P4's host receive since boot that saw one or more
  line errors or overflows on its UART from the host, plus restarts of that receive. Each is host
  bytes lost or corrupted. A `flash-bridge` update rewinds over any it costs; outside one it
  should stay 0. Each restart also logs its reason, `host UART receive stopped (…)`, `host UART
  receive overflowed` or `host UART reader lost its place …`.
- **`board  …`**: what carries the nodes, `carrier-6`, `carrier-10` or `carrier-14`, and the slot
  names it takes, or `no carrier`, beside the fault saying no node is driven.
- **`radio  …`**: the C6's address, firmware, reset cause and last phase. After a
  C6 restart under a running P4, `last reset` names the C6's cause too.
- **`fault  …`**: a fault the bridge reports while `status` waits for its counters, such as the
  P4 updating its radio. One line per report, and the counters follow.
- **`sd card  …`**: the bridge's microSD card, its size and free space; see "The SD card".
- **`sd log  …`**: the bridge's log on that card: the setting, then what it is doing; see "The SD
  card".
- **`sd speed  …`**: the card's bus clock setting, `8 MHz` or `20 MHz`; see "The SD card".
- **`pool  …`**: the channel pool the bridge holds and cuts; see "Channel pools".
- **`scan  …`**: what the bridge scans, `stopped`, `wifi` or `wifi + bluetooth`; see "The scan".
- **`bluetooth  …`**: the slot the bridge gave the Bluetooth scan, by its silk name, or `none`; see
  "Bluetooth".
- **`host  …`**, **`pairing  …`** and **`phones  …`**, and the **`bluetooth host  …`**
  counters: the Bluetooth host link; see "The Bluetooth link".
- **`slots  …`**: the slots the bridge hears a node in, by the carrier's silk names (`N1 N2 N8`),
  or `none`.
- **`share  N1   21 channels  1,3,5,…`**: one line per node holding a share of the bridge's plan,
  by slot, with `bluetooth` for the Bluetooth node; `shares  none` while none does, as while the
  scan is stopped. `unswept  …` follows when the pool holds channels no node can tune. They come
  from the plan report the bridge sends behind its counters, and read `shares  not reported` if
  none arrives within a second.

`wartui reset` takes about thirty seconds to fail on a node named by path. The board it is for
answers nothing, so it transmits before anything has identified itself. A node that is not reading
takes one packet and queues the rest, and closing the port waits for them.

`run` never pays this cost. It asks a CH343 every 500 ms until the bridge answers, since a CH343
drains whatever it is sent, and any other port with one frame. Once the bridge has answered, it
sends a status poll whenever 10 s pass without a frame, since the P4 stops writing to a host it has
not heard from in 15 s. Toward a bridge on another major or build that poll is an `Identify`, the
one frame such a bridge decodes.

`wartui reset` never sweeps, because a `Reset` sent down the wrong port reboots the wrong board. It
goes to the `--bridge` board, else the CH343 the bridge was remembered on, else the only CH343
attached. With several and none known, it asks for `--bridge` rather than guessing. An address is
matched by asking each CH343, except the remembered bridge's own, which goes to its remembered port
unasked; one no CH343 answers with is refused before anything is opened. The P4 comes back on the
same port, since its CH343 stays on the bus.

**`--log-file` is the only way to see the transport's own account of a run**: the view owns the
terminal, so without it nothing is logged. It records which port was resolved, whether it opened,
and why a link went down, once per reason, since somebody else's port is retried every 750 ms all
capture. The GPS reader logs searching, its first fix, stale fixes, recovery, and unreadable or
removed receivers on transitions, not every sentence or satellite-count change. Reopening a failed
port does not count as recovery until a valid fix or no-fix report arrives. The log also records each
time the host falls behind the bridge and when it catches up, with both frames' bridge stamps. Behind
is 100 ms over USB and 500 ms over Bluetooth, whose connection interval clumps delivery. Every line the
bridge sends is logged as `bridge: …`, faults at `warn`, such as `the radio has stopped answering`.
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

`RUST_LOG=debug` adds GPS probe attempts, each retry, undecodable frames, and dropped bulk
commands.

The log never carries the API keys, at any level, so it is safe to attach to a bug report.

### Telling the boards apart

USB-plugged nodes share a vendor and product ID and sit on adjacent device nodes, so a path says
nothing about which board it reaches. `wartui ports` names them:

```
$ wartui ports
/dev/serial/by-id/usb-1a86_USB_Single_Serial_AAAAAAAAAA-if00
  02:00:5E:10:96:C4     P4 bridge on a CH343  (1a86:55d3)
/dev/serial/by-id/usb-Espressif_USB_JTAG_serial_debug_unit_02:00:5E:10:9D:24-if00
  02:00:5E:10:9D:24     USB JTAG/serial debug unit  (303a:1001)
```

**A node's USB serial number is its MAC**, so the OS already pairs each node's device node with
its radio's address: nothing opened, no `esp` tool, no reflash. It is also why each board has its
own `by-id` name, built by udev from the serial. Other USB devices carry a manufacturing serial;
one reporting none reads `address not reported` and is named by its socket.

**The P4 bridge is reached through its board's CH343** (`1a86:55d3`), whose serial number is the
CH343's own. So `wartui ports` asks each CH343, every 500 ms for up to 3 s, and prints the address
its `Ready` names: the C6's MAC, or the P4's own MAC when the C6 never answered. A CH343 that does
not answer reads `not answering`, as a blank P4 does, and one another program holds reads
`busy or refused`.

The bridge is the `P4 bridge on a CH343` row, with the address the header shows for the bridge. A
node is a row whose heartbeats `wartui sniff` attributes to its address. Either name works as
`--bridge`, as does an address's last one to five octets (two hex digits each) when exactly one
bridge answers with it. An address names only a bridge that answers, and a path
is opened as given. `--bridge 44:C0` is how a bridge is read off the header. Several matches
are refused with a list, never guessed. Keep the address: a device node moves when the board
re-enumerates and a `by-path` name moves with the cable, but an address moves only with the board.

```sh
wartui --bridge 02:00:5E:10:44:C0
wartui status --bridge 44:C0
```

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
which needs 64-bit atomics the target lacks. CI builds this target on every PR, in the `mips` job
of `.github/workflows/wartui.yml`.

The Pager app builds the same way with `-p wartui-pager`;
[its manual](../wartui-pager/README.md#installing) packages it as a payload.

The workspace adapts to the target on its own:

| What                      | How                                                         | Why                                                                                                                           |
| ------------------------- | ----------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| libdbus                   | `wartui-desktop` turns on `libdbus-sys`'s `vendored`        | The target has no libdbus to link, so it builds from source                                                                   |
| 64-bit atomics            | `wartui-bridge` and `wartui-core` use `portable-atomic`     | 32-bit MIPS has no `AtomicU64` in std; portable-atomic's is lock-based there                                                  |
| A plain static executable | `.cargo/config.toml` sets `-C relocation-model=static`      | Zig's static-pie fails to link on MIPS when stripped, and unstripped dies with SIGILL at the first thread start               |
| `nusb`                    | `wartui-usb` leaves it out, so `--usb-fd` is unavailable    | nusb 0.2.9's usbfs timer does not compile against rustix's libc backend there, and the device has serial ports of its own     |

A `RUSTFLAGS` in the environment replaces the config's flags rather than adding to them. Include
`-C relocation-model=static` in it.

Zig 0.16 and 0.17.1 both have the static-pie fault.
[`docs/mips-build-findings.md`](../../docs/mips-build-findings.md) has the builds tried on a 24KEc
and what each did, wartui's own included.

On this target the view does not start: `run` stops at `preparing the terminal` with
`Not a tty (os error 25)`. rustix 1.1.6 cannot set a terminal's modes on 32-bit MIPS under musl.
The commands that draw no view run. [`docs/pager-findings.md`](../../docs/pager-findings.md) has
the cause and a WiFi Pineapple Pager bench.

## Android, in Termux

wartui runs on an Android phone, in the Termux terminal app, with the bridge on the phone's USB
port. It is for bench work with a phone as the host. It is a terminal program, not an app.

A terminal on Android has no serial ports. `termux-usb` asks Android for the bridge's USB device,
opens it and hands wartui the open descriptor, and `tools/termux/wartui-usb` does that for you.
wartui then drives the CH343 itself. The global flag behind it is `--usb-fd N`, also read from
`TERMUX_USB_FD`, the variable `termux-usb -E` sets.

You need:

- Termux and the Termux:API app, both from Termux's GitHub releases, and `pkg install termux-api`
  in Termux. Take Termux's `apt-android-7` build. The two must come from the same source to work
  together, and on Android 17 F-Droid's Termux is refused as too old. Android warns that each is
  built for an older version: install anyway. Google Play's Termux is a different app, not the one
  this is tested with;
- Android 12 or later;
- a USB-C cable from the phone to the bridge board's CH343 port. The phone powers what that port
  powers.

Build it on a computer with the Android NDK, then copy it and the script to the phone:

```sh
tools/termux/build.sh
adb push target/aarch64-linux-android/release/wartui tools/termux/wartui-usb /sdcard/Download/
```

In Termux, after `termux-setup-storage` once:

```sh
cp ~/storage/downloads/wartui ~/storage/downloads/wartui-usb $PREFIX/bin/
chmod +x $PREFIX/bin/wartui $PREFIX/bin/wartui-usb
```

Run every command through `wartui-usb`, with wartui's arguments:

```sh
wartui-usb status
wartui-usb run --gps bridge
```

Android asks for permission to use the device once per plug. With several USB devices attached,
name the bridge's: `WARTUI_USB_DEVICE=/dev/bus/usb/001/002 wartui-usb status` (`termux-usb -l`
lists them). Plain `wartui` with no descriptor says to run it through `wartui-usb`.

| Works                                                       | Notes                                           |
|-------------------------------------------------------------|-------------------------------------------------|
| `ports`, `status`, `sniff`, `run`                           | `run --gps bridge` positions from the bridge    |
| `reset`, `power-cycle`, `fan`, `pool`, `scan`, `sd`         |                                                 |
| `ota --image`, `flash-bridge --image`                       | Over the link, from an image file on the phone  |
| `bluetooth pair`, `bluetooth forget`                        | Over USB: `pair` opens the pairing window       |
| `export`, `--sim`                                           | Need no bridge                                  |

| Does not work                         | Why                                                               |
|---------------------------------------|-------------------------------------------------------------------|
| `--link bluetooth`                    | A terminal has no route to the phone's Bluetooth; use the app     |
| `flash-fleet`, a new board's setup    | Both need `espflash` and a serial port                            |
| A GPS puck on the phone               | No serial ports; use `--gps bridge`                               |
| Firmware built from a checkout        | The phone has no checkout; pass `--image`, or use a release build |

Termux's extra-keys row has `ESC` and the arrow keys. `q` quits the view.

## Android, in the terminal app

`wartui-terminal` is an Android app that is a terminal with wartui in it: the same binary, on
Termux's terminal widget, with no Termux to install. It is a bench tool, not the phone app.
[`docs/android-terminal-findings.md`](../../docs/android-terminal-findings.md) is its bench on a
Pixel 8: what Android asks, the link it gives, and what it reports of a bridge that forgot the
phone.

It reaches the bridge over USB, on the phone's port, and over Bluetooth. Android gives a USB
device and its Bluetooth to an app, not to a program the app runs. So the app opens the bridge's
CH343 and hands wartui the open descriptor over a socket of its own, and wartui drives the CH343
itself, as it does in Termux. The app also works the phone's Bluetooth for wartui, over the same
socket.

You need:

- Android 12 or later;
- a USB-C cable from the phone to the bridge board's CH343 port. The phone powers what that port
  powers;
- a computer with the Android SDK and NDK to build it.

Install it over adb:

```sh
tools/android/build.sh
adb install -r target/phone/android/wartui-terminal.apk
```

The app opens on a shell. Type wartui's commands as on a desktop:

```sh
wartui status
wartui run --gps bridge
wartui export
```

Android asks to let wartui use the bridge. A command run before you answer says that Android is
asking, and goes on once you allow it. Refuse, and the next commands say so until the bridge is
plugged in again. Android keeps its question in a window of its own, which is left
behind when you switch apps: if a command says Android is asking and nothing is on screen, plug
the bridge in again. Leave one bridge plugged in: with two, the app picks neither. A run that
loses the cable picks the bridge up when it is plugged in again, as on a desktop.

**Over Bluetooth, pair the phone once, with the bridge on its port.** The app asks to find and
connect to nearby devices as it opens: allow it.

```sh
wartui bluetooth pair               # opens the bridge's pairing window, over USB
wartui status --link bluetooth      # Android asks to pair with the bridge: accept
wartui run --link bluetooth --gps bridge
```

The bridge serves a Bluetooth host 15 s after its USB link goes quiet, so with the cable still
in, the first command over Bluetooth waits that long. After the pairing the cable can come out.
"The Bluetooth link" has the rest: how wartui finds the bridge, the pairing window, and what an
unpaired host reads.

| Android says no | wartui's error holds | The fix |
|---|---|---|
| Nearby devices is not allowed | `Android does not let wartui use Bluetooth` | Settings → Apps → wartui → Permissions → Nearby devices |
| Bluetooth is off | `Bluetooth is off on this phone` | Turn it on |
| The bridge cleared its bonds, as `wartui bluetooth forget` does | `the bridge holds no bond for this phone` | Settings → Connected devices → the bridge → Forget, then pair again as above |

| Works                                                       | Notes                                           |
|-------------------------------------------------------------|-------------------------------------------------|
| `ports`, `status`, `sniff`, `run`                           | `run --gps bridge` positions from the bridge    |
| `reset`, `power-cycle`, `fan`, `pool`, `scan`, `sd`         |                                                 |
| `ota --image`, `flash-bridge --image`                       | Over the link, from an image file on the phone  |
| `--link bluetooth`, `bluetooth pair`, `bluetooth forget`    | Pair first, as above                            |
| `export`, `--sim`                                           | Need no bridge                                  |

| Does not work                         | Why                                                               |
|---------------------------------------|-------------------------------------------------------------------|
| `flash-fleet`, a new board's setup    | Both need `espflash` and a serial port                            |
| A GPS puck on the phone               | No serial ports; use `--gps bridge`                               |
| Firmware built from a checkout        | The phone has no checkout; pass `--image`, or use a release build |

| | |
|---|---|
| Keys | A row under the terminal has `Esc`, `Tab`, `Ctrl` and the arrows. `Ctrl` holds for the next key. Tap the terminal for the keyboard. |
| Text size | The terminal opens at the largest size that fits 58 columns across the screen. Pinch to change it. |
| Captures | The working directory is the app's directory on shared storage. Copy a capture off with `adb pull /sdcard/Android/data/racing.deadbear.wartui.terminal/files/`. |
| Settings | `wartui.toml` is in the app's private storage. |
| Leaving the app | A command runs on in the background until Android stops the app. |
| `exit` | Ends the shell. `Enter` then closes the terminal. |

Uninstalling the app deletes its captures and its settings. Pull the captures first. Each machine
signs the app with a debug key of its own, so Android refuses a build from another machine, or
from CI, over an installed one until that one is uninstalled.
