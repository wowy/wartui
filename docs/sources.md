# Sighting sources

A capture takes sightings from the fleet's nodes, and from other receivers on the host: the
WiFi Pineapple Pager's radios and a phone's. Each is a source. This is the design every source is
built against, and issue #744 lists the work that builds it.

A source adds what the nodes cannot hear, such as 6 GHz Wi-Fi or a cell tower, or takes a job from
them, such as Bluetooth, which otherwise costs the fleet a whole node.

## What a source is

- **A source is a host-side feed.** It runs on the host, beside the link to the device. Nothing
  on the node bus or the host link changes for one, and no firmware version moves.
- **A capture needs a device or a source of its own.** With no device, its host sources are all it
  has ([§ "A capture with no device"](#a-capture-with-no-device)). `wartui run` needs a device.
- **A front end owns its sources.** The Pager app owns the Pager's, and the phone app the phone's.
  `wartui-core` knows only the feed. A source starts when the run's scan starts and stops when
  it stops.
- **The fleet is a source too**, in a capture with a device. Its sightings arrive over the link,
  not through a feed.

## A capture with no device

A capture can run from the host's own sources alone. A front end asks for one by starting a session
with no link (`wartui_app::session::Session::start`), because the operator chose it.

- **The choice holds for the whole capture.** A device cannot be attached or dropped while it runs.
- **It is never a fallback.** A capture started for a device that does not answer waits for it and
  shows the fault. Going on without it would hide a loose cable.
- **It needs a source for its scan type.** A Wi-Fi scan needs a Wi-Fi or a cell source. A Wi-Fi and
  Bluetooth scan needs a Bluetooth source as well, named for the job. Without them the start is
  refused before a file is created (`Refusal::NoSource`). `session::missing_source` is the rule, so
  a front end can ask it first.
- **Only what is configured counts.** A source that is refused or has its radio off shows its state,
  and the capture goes on.
- **It starts by itself.** The sources scan from the engine's first tick, or once a fix has held for
  2 s in a capture that waits for one. The operator can start without the fix.
- **It stops at once.** There is no device to wait for. Nothing restarts the scan after a stop.
- **Nothing is sent, and no screen names a fault or a node.** No device is missing from it.
- **The phone app offers it with nothing connected.** Its Scan tab starts one from the phone's
  radios that are switched on, and says which switch a locked start needs
  (`crates/wartui-mobile/src/scan.rs`).
- **`capture.link` holds `none`.** NULL is the simulator's. The file has no `source` row for the
  fleet, no bridge and no node. It exports and uploads as any capture does.

## The feed

`wartui_core::source::SightingFeed` takes typed sightings from a source. It follows
`wartui_core::feed::FixFeed`, which takes a phone's fixes the same way.

- **It is bounded and never blocks.** A push that finds it full drops the sighting and counts it.
  A platform delivers results on a thread of its own choosing, and a stalled one would stall the
  platform's scanner.
- **A sighting carries the time it was heard**, on the host's clock. A platform redelivers cached
  results, so arrival says nothing about when a network was heard. An adapter whose platform
  stamps another clock derives the time from the result's age.
- **A sighting older than 30 s when the engine takes it is refused, and counted**, whatever source
  heard it (`source::MAX_AGE`). It is placed where the host was when it was heard
  ([§ "Through the engine"](#through-the-engine)), from positions the engine keeps that long, so its
  age is no position error. One stamped ahead of the clock is taken as heard then.
- **The limit is longer than a scan.** A platform that delivers a whole scan at its end can stamp
  the first channel seconds before the last, and a limit under the scan's length refuses part of
  every scan. A Galaxy Z Flip 8's results arrive up to 6.8 s old (`docs/android-app-findings.md`).
- **The age is measured as the engine takes the sighting**, against the time the event carries, so
  the wait in the feed counts toward it. The feed refuses an old sighting at the push too, which
  only saves the queue: the engine's check is the rule.
- **A position is as good as the stamp.** A phone that stamps a whole scan at its end, as the Pixel 8
  does, has every result placed where the scan ended, off by up to the scan's length, about 3.4 s. A
  stamp of whole seconds, as the Pager's Wi-Fi and its Bluetooth over USB give, is off by up to one.
- **The feed names no platform type**, no `rusqlite` and no `async`, so it compiles for a phone
  and tests against an invented clock.

## Through the engine

The runtime drains each feed and hands the engine an `Event::Source`, carrying one source's
sightings. A sighting never goes from a feed to the store directly.

- **The engine stays pure.** It reads no feed and no clock. `runtime::drive` does both.
- **A sighting is ordered against the run.** The engine records a source's sighting only while
  the run wants a scan, so nothing is recorded after a stop.
- **An excluded SSID is never captured, from any source.** The engine drops it before it counts
  or is recorded, as it does a node's. A cell's operator name is not an SSID, and is never matched.
- **The engine places it where the host was when it was heard**, for a cell as for a network. A
  node's sighting reaches the engine as it is heard, and is placed where the host is then.
  - The engine keeps the live fixes of the last 35 s, about one a second, each by when a receiver's
    arrived, since its own stamp is satellite time, or when a platform's was taken
    (`crates/wartui-core/src/engine/history.rs`).
  - They are kept by the monotonic clock, and a sighting is placed by its age. A wall clock corrected
    during a capture moves neither.
  - With a fix on each side of the heard time, both from one kind of source, the position is on the
    straight line between them, and its accuracy is the worse of the two.
  - With a fix on one side alone, or two kinds of source, it is the nearer fix, unmoved.
  - A fix counts only within the position chain's age limit of the heard time, 5 s. With none, the
    sighting takes a typed-in position, or is recorded with none. It is never dropped for that.
- **A drain is taken in the order its sightings were heard.** A platform hands a scan over in no
  order.
- **A count by channel takes the frequency.** A 6 GHz sighting never counts toward the 2.4 or
  5 GHz channel that shares its number.
- **Cells are counted apart.** A cell adds to its own sighting count and its own estimate of
  distinct cells, and to no Wi-Fi, Bluetooth, band or channel count.
- **Counts are kept per source**: sightings, and what the feed dropped or refused. They reach
  every front end through the snapshot.

## Deduplication

A node deduplicates what it hears before it reports. A platform's scanner does not: it reports
an access point at each scan and an advertiser at each advertisement. The engine deduplicates a
host source's sightings by the node's rule (`wartui_proto::dedup`), so every source's rows mean
the same thing.

- **Each source has a table of 1,024 addresses, or cells by their whole identity.** One in it was
  recorded, and is suppressed. The rules below say address for both.
- **An entry expires 60 s after its address was last recorded.** The next sighting of it is
  recorded. A node's ring uses the same figure (`wartui_proto::dedup`).
- **A sighting stronger by a margin than any recorded for its address is recorded at once**: 5 dB
  for Wi-Fi and 10 dB for Bluetooth, the node's margins, and 1 dB for a cell. The export
  writes the strongest sighting's position, so a host driving toward a network has a better one to
  offer.
- **A cell's margin is 1 dB because its rows are few.** No node hears a cell, so the node's rule has
  no margin for one. A signal is in whole dBm, so 1 dB records every sighting stronger than the
  window's best, and a cell whose sightings are all placed is exported from where it was heard
  strongest. A wider margin gives that up to save few rows, and 0 dB adds only repeats
  (`docs/android-app-findings.md` § "The margin for a stronger cell").
- **A full table evicts its oldest-inserted entry**, as the node's ring does. An evicted address
  is recorded at its next sighting, so a busy neighborhood turns the table over faster than the
  timer.
- **Two sources never deduplicate each other.** Which source heard a network is what the capture
  is asked.
- **A stop empties every table**, as it empties a node's ring, so a capture starts with nothing
  recorded.
- **The host table is the engine's own** (`crates/wartui-core/src/engine/dedup.rs`), not the
  node's ring: the ring holds none of the per-address state the two rules below read, and a
  change to it would move what every node image builds from.

The host knows two things a node does not, and each records a sighting the rule above would
suppress:

- **A placed sighting, when none recorded for its address in the window was placed.** The export
  writes a network only from a placed sighting, and ranks placed above stronger. Signal alone
  would drop the only placed sighting of a network first heard before a fix.
- **A sighting carrying an SSID, a roaming consortium or a manufacturer identifier that none
  recorded for its address has.** A hidden network names itself only in some frames, and an
  advertiser only in some advertisements, and the export fills a winner's blank column from the
  window's other rows. A node's pending buffer merges these before it reports. A cell's operator
  name is no such reason: it names the network, not the cell.

The fleet's sightings pass through no host deduplication.

## Kinds of sighting

- **`RecordKind` is the node bus's, and stays Wi-Fi and BLE.** The feed has a sighting type of its
  own on the host, and its Wi-Fi and Bluetooth sightings are stored as the same `wifi` and `ble`
  the nodes' are.
- **A Wi-Fi sighting's security is the node's `AuthMode` token**, the vocabulary
  `wartui_proto::beacon` writes, since the export quotes the stored text into the row. Each
  adapter maps its platform's description onto it, and a mode the vocabulary lacks takes
  `[UNDEFINED]`, as the node gives OWE or a key management it does not read. A platform's own
  string is never stored.
- **A cell tower is a kind of its own**: `Sighting::Cell`, stored in `cell_observation`. It is
  recorded in a Wi-Fi run as in a Wi-Fi and Bluetooth one.
- **A cell is kept only with its full identity**: its technology (GSM, WCDMA, LTE or NR), network
  codes, area and cell ID. A platform often reports a neighbor by its physical ID alone, which names
  no tower, and an area or cell ID can be a placeholder for one not known: 0, all ones, or the area
  3GPP TS 23.003 reserves, one below all ones. `wartui_core::cell::CellId::new` is the one check, for
  every adapter, and its module docs give the reasons.
- **No log holds a cell's identity or its operator's name**, at any level: with a time, a cell says
  where the operator was. Their `Debug` leaves them out.
- **A new kind adds a feed variant and a table of its own.** A Meshtastic or Meshcore node, or an
  aircraft heard over ADS-B, is not a network: it has no BSSID, security or channel. It never adds
  columns to `observation`, and never a `RecordKind` value. Its source is still a `source` row.

## In the store

| Table | Column | Holds |
|---|---|---|
| `capture` | `link` | `none` for a capture with no device, else the link to the device: `usb`, `bluetooth`, or NULL under `--sim` |
| `source` | `id` | The key `observation.source` names |
| | `kind` | Who heard it: `fleet`, `pager`, `phone` or `sim` |
| | `radio` | With what: `wifi`, `bluetooth` or `cellular`. NULL for the fleet, whose nodes do both |
| | `name` | What the source calls itself, such as the interface or the phone's model |
| | `capabilities` | What it reported it can do, as text, such as its bands |
| | `first_seen` | When the capture first heard from it |
| `observation` | `source` | The row's source. Never NULL |
| | `slot` | The node's slot, for the fleet's rows. NULL for any other source |
| | `channel` | The channel number within its band, 0 for Bluetooth. It names no band |
| | `freq_mhz` | The center frequency a Wi-Fi sighting was heard on. NULL for Bluetooth, and for a node's row whose channel is not in the scan table |
| | `raw_body` | A node record's own bytes. NULL for any other source |
| `cell_observation` | `source` | The row's source, always a host's. Never NULL |
| | `tech` | `gsm`, `wcdma`, `lte` or `nr` |
| | `mcc`, `mnc` | The network's codes, as text: `01` and `001` are two networks |
| | `area` | The LAC of a GSM or WCDMA cell, the TAC of an LTE or NR one |
| | `cell_id` | The cell within the network |
| | `arfcn` | The channel number. NULL when unknown |
| | `operator` | The operator's name. NULL when unknown |
| | `dbm` | The signal, which each technology measures its own way |

- **The fleet is one `source` row**, written when the device connects. `observation.slot` and the
  `node` table already name the node.
- **Both sighting tables take their `id` from one sequence**, which the writer thread owns, so a
  range of ids covers both. An upload splits at one id. A batch that fails leaves a gap, and no id
  is used twice.
- **Neither table's `source` carries a foreign key.** The writer runs with `foreign_keys` on, and a
  sighting whose `source` row had not been written would fail its whole batch, which is lost.
- **A band is read from `freq_mhz`, never from a channel number alone.** A 6 GHz channel number
  is also a 2.4 or 5 GHz one. A host source's Wi-Fi row always carries the frequency. A node's
  carries the scan table's for the channel it reported, and NULL for channel 0 or a channel
  outside the table, which a reader takes as no known band. Every reader that asks the scan table about a row's channel asks by
  frequency instead: the export's `Channel` and `Frequency` columns and its bands, and the
  engine's per-channel count and band estimates.
- **`raw_body` is for a re-parse by wartui's own decoder**, so only a node's record goes there.
  Bytes in another format would be misread as one.
- **`rx_at` is when a host source heard the sighting**, and when the engine took a node's, which is
  as it was heard. A row's time and position are of one moment. So rows are not in `rx_at` order by
  `id`: a host source's can be up to 30 s earlier than the rows before it. The export sorts by
  `rx_at`. A map's trail reads by `id`, and counts a host source's late row without drawing to it
  (`crates/wartui-core/src/trail.rs` `//!`). The peak rates of `wartui analyze` read the fleet's rows
  alone.

## What a source says about itself

A source reports its state as plain data, and each front end words it
(`.claude/rules/operator-text.md`):

| State | Meaning |
|---|---|
| Off | The operator has not turned it on |
| Running | It is delivering sightings |
| 6 GHz off | It is delivering sightings, and nothing it reads hears 6 GHz. Only the Pager's Wi-Fi gives it: 6 GHz is the main thing it adds, since the nodes hear only 2.4 and 5 GHz |
| Waiting | The platform is holding it back, as Android does a Wi-Fi scan asked for too often, or its scan failed and is tried again |
| Radio off | The radio, or a service its scan needs, is switched off |
| Refused | The platform denied it, as with a permission not granted |
| Absent | The host has no such radio |

**A source's state reaches the engine as an event.** The adapter reports each change to its
feed, and its state again at least every 10 s. The runtime hands the engine an
`Event::SourceState` for a change, and for a source that has reported nothing for 30 s, three
missed reports, which is shown as not answering: an adapter whose thread died says nothing. The
snapshot carries the state to every front end. A state is only shown. It changes nothing the fleet
scans.

**A run's end keeps the state each source ended in.** The end turns every source off, so an
adapter's `Off` after it says nothing of how the source fared: the snapshot keeps what came
before, and a stopped capture's stats can still say a source was refused, or had its 6 GHz off.

A screen names a source as the operator knows it, "phone Wi-Fi" or "Pager Bluetooth", never by an
API or a chip.

## Bluetooth

A capture takes Bluetooth from one place, for the whole run: the fleet, or a host source. Two at
once would cost the fleet a node and add little.

- **A run's scan type is picked at its start and holds for the run**: Wi-Fi, or Wi-Fi and
  Bluetooth. An operator who wants the other stops the capture and starts it again. A run started
  on Wi-Fi alone runs no Bluetooth source.
- **The run's configuration says who has Bluetooth.** In a Wi-Fi and Bluetooth run that names a
  host source for it (`EngineConfig::bluetooth_source`), the source has it from the first start to
  the end, and the engine asks the fleet for Wi-Fi alone at every start, restart and reconnect. A
  reconnect in such a run does not adopt what the device reports, which another host may have
  changed. An id that names no configured Bluetooth source is a front end's mistake: the engine
  logs a warning, and the fleet scans the run's Bluetooth.
- **There is no fallback.** The operator chose the receiver. A source that is refused, waiting,
  absent, silent or has its radio off keeps the job, and the operator sees its state and a count
  that stops rising. A node taking over would hide the problem and go against the choice.

### The phone's Bluetooth

It runs in a capture started with Bluetooth and the phone's switch for it on
(`crates/wartui-mobile/src/source.rs`). The phone's headline reads `scan wifi + bt` in such a
capture: it scans both, and the nodes scan Wi-Fi alone.

A sighting keeps:

| It keeps | As |
|---|---|
| The address | As Android gives it. A sighting whose address does not parse is dropped and counted |
| The name | The advertised local name's bytes, as sent. The phone scans legacy advertisements alone, as a node does, and one holds at most 29 bytes of name. The feed takes up to 248, the longest Bluetooth allows, so a source that hears extended advertisements keeps theirs whole |
| The company identifier | From the manufacturer data, when it sent some |
| The signal | In dBm. A sighting with no reading is dropped and counted, since the value that says so, 127, would pass for the strongest |

It has no `raw_body`, as no host source's row has.

**The phone's adapter skips the operator's own bonded devices.** Android can report a bonded
device under its permanent address rather than the random one it advertises, so a sighting would
record an address that names the operator's own headphones or watch.

### The phone's cell towers

It runs in every capture started with the phone's switch for it on, Wi-Fi alone or with Bluetooth
(`crates/wartui-mobile/src/source.rs`). It takes no job from the nodes, which hear no cell. A phone
with no cellular radio has no such source and no switch for one.

A sighting keeps:

| It keeps | As |
|---|---|
| The identity | Technology, network codes, area and cell ID, with the MNC's leading zeros |
| The channel number | The ARFCN, UARFCN, EARFCN or NRARFCN, when known |
| The operator's name | As the phone gives it. A blank one is none |
| The signal | In dBm |

Two kinds of result are dropped and counted as invalid:

- **A cell with no full identity.** A phone knows most neighboring cells by their physical ID alone.
- **A cell with no signal reading**, or one outside -200 to 0 dBm. Android gives the largest `int`
  for a signal it does not know, which would pass for the strongest.

They are ordinary, so they are counted and never logged. On the bench no cell arrived older than 2 s
(`docs/android-app-findings.md` § "Phone cell towers").

### The Pager's Bluetooth

It runs in a WiFi + BT capture started with `[pager] bluetooth` on, which it is not by default
(`crates/wartui-pager/src/source/bluetooth.rs`). It is an option and not the main way: a device with
external antennas hears more. Each link reads the Pager's one adapter its own way:

| Link | Who holds the adapter | The source |
|---|---|---|
| USB, or no device | Hak5's `blue5` | Reads what `blue5` hears from the `pineapple` daemon, each second, with `GET` alone (`source/blue5.rs`) |
| Bluetooth | The capture, for its link | Listens on it beside the link, a passive scan for half of the time (`wartui_central::CentralRadio::listen`) |

- **Over USB or with no device it is `Radio off`** when `blue5` does not run, scans no LE or has no
  adapter up, or three polls in a row fail.
- **Over Bluetooth it is `Waiting`** while no link is up and while the driver searches for the
  device, which always comes first, and `Radio off` once the adapter has failed.

A sighting keeps:

| It keeps | As |
|---|---|
| The address | As advertised. One that does not parse is skipped. Over Bluetooth, so is one the adapter resolved to a bonded device's identity |
| The name | Its bytes, when it is known. Over USB one past 248 bytes is dropped to empty, and over Bluetooth it is read as a node reads its own |
| The company identifier | From the manufacturer data, when it sent some |
| The signal | In dBm. A sighting with no reading is skipped |
| The time | Over USB `blue5`'s stamp, in whole seconds. Over Bluetooth the moment it was heard |

**Only LE is taken.** `blue5` lists classic devices too, which no node hears, and one heard both
ways, whose signal may be a classic packet's. Both are skipped.

## In the export

- **Every source competes for a network's best signal and position.** The fold has no source
  filter: a window's row is its strongest positioned sighting, whoever heard it.
- **A network only a host source heard is exported**, like any other.
- **A band is read from `freq_mhz`**: 2,400 to 2,500 MHz is 2.4 GHz, 4,900 to 5,900 MHz is 5 GHz
  and 5,925 to 7,125 MHz is 6 GHz. NULL, or anything else, is no known band.
- **A cell is folded as a network is**, by its identity: one row per window, its strongest
  positioned sighting, or every positioned sighting when nothing folds. A row with no operator name
  takes one from its window's other sightings. Cells and networks share one file, in one time order.
- **A cell's row is written as WiGLE's Android app writes one** (`export/cells.rs`):

  | Column | Holds | Example |
  |---|---|---|
  | `MAC` | `{mcc}{mnc}_{area}_{cell_id}` | `00101_1234_56789` |
  | `SSID` | The operator's name, or blank | `Test Net` |
  | `AuthMode` | `{type};{mcc}{mnc}` | `LTE;00101` |
  | `Channel` | The channel number, or blank | `5110` |
  | `RSSI` | The signal in dBm | `-95` |
  | `Type` | `GSM`, `WCDMA`, `LTE` or `NR` | `LTE` |

  `Frequency`, `RCOIs` and `MfgrId` are blank. The time and position columns are as any row's.
- **A 6 GHz row's `Channel` is its own channel number, and its `Frequency` its center MHz**:
  `37` and `6135`. WiGLE's v1.6 format defines `Channel` as "Integer channel value for the
  observed signal" and `Frequency` as "Integer center frequency value in MHz for the observed
  signal", and WiGLE's own Android app writes a 6 GHz row the same way. A row with no frequency
  gets a blank `Frequency`.
- **Totals are kept per source beside the per-slot ones.** A row with no slot counts in its
  source's total. `wartui analyze` and an upload's confirmation list them when a capture holds a
  source beside the fleet.
