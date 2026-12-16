# Sighting sources

A capture takes sightings from the fleet's nodes, and from other receivers on the host: the
WiFi Pineapple Pager's radios and a phone's. Each is a source. This is the design every source is
built against, and issue #744 lists the work that builds it.

A source adds what the nodes cannot hear, such as 6 GHz Wi-Fi, or takes a job from them, such as
Bluetooth, which otherwise costs the fleet a whole node.

## What a source is

- **A source is a host-side feed.** It runs on the host, beside the link to the device. Nothing
  on the node bus or the host link changes for one, and no firmware version moves.
- **A capture still needs a device.** A source adds to a capture and never starts one.
- **A front end owns its sources.** The Pager app owns the Pager's, and the phone app the phone's.
  `wartui-core` knows only the feed. A source starts when the run's scan starts and stops when
  it stops.
- **The fleet is a source too**, the one every capture has. Its sightings arrive over the link,
  not through a feed.

## The feed

`wartui_core::source::SightingFeed` takes typed sightings from a source. It follows
`wartui_core::feed::FixFeed`, which takes a phone's fixes the same way.

- **It is bounded and never blocks.** A push that finds it full drops the sighting and counts it.
  A platform delivers results on a thread of its own choosing, and a stalled one would stall the
  platform's scanner.
- **A sighting carries the time it was heard**, on the host's clock. A platform redelivers cached
  results, so arrival says nothing about when a network was heard. An adapter whose platform
  stamps another clock derives the time from the result's age.
- **A sighting older than 5 s at arrival is refused, and counted.** A sighting is placed where the
  host is when it arrives, so its age is its position error: 5 s is about 150 m at highway speed.
  One stamped ahead of the clock is taken as heard at its arrival.
- **The feed names no platform type**, no `rusqlite` and no `async`, so it compiles for a phone
  and tests against an invented clock.

## Through the engine

The runtime drains each feed and hands the engine an `Event::Source`, carrying one source's
sightings. A sighting never goes from a feed to the store directly.

- **The engine stays pure.** It reads no feed and no clock. `runtime::drive` does both.
- **A sighting is ordered against the run.** The engine records a source's sighting only while
  the run wants a scan, so nothing is recorded after a stop.
- **An excluded SSID is never captured, from any source.** The engine drops it before it counts
  or is recorded, as it does a node's.
- **The engine places it**, through the capture's `PositionChain`, as it places a node's.
- **Counts are kept per source**: sightings, and what the feed dropped or refused. They reach
  every front end through the snapshot.

## Deduplication

A node deduplicates what it hears before it reports. A platform's scanner does not: it reports
an access point at each scan and an advertiser at each advertisement.

- The engine keeps one sighting per address and source in a 60 s deduplication window.
- A stronger sighting inside the window is always kept, and restarts no window. The export picks
  a network's best signal, so the strongest is the one that matters.
- Two sources never deduplicate each other. Which source heard a network is what the capture is
  asked.
- The table is bounded, and evicts its oldest entry when full. An evicted address is recorded
  again at its next sighting.

The fleet's sightings pass through no host deduplication.

## Kinds of sighting

- **`RecordKind` is the node bus's, and stays Wi-Fi and BLE.** The feed has a sighting type of its
  own on the host, and its Wi-Fi and Bluetooth sightings are stored as the same `wifi` and `ble`
  the nodes' are.
- **A new kind adds a feed variant and a table of its own.** A Meshtastic or Meshcore node, or an
  aircraft heard over ADS-B, is not a network: it has no BSSID, security or channel. It never adds
  columns to `observation`, and never a `RecordKind` value. Its source is still a `source` row.

## In the store

| Table | Column | Holds |
|---|---|---|
| `source` | `id` | The key `observation.source` names |
| | `kind` | Who heard it: `fleet`, `pager`, `phone` or `sim` |
| | `radio` | With what: `wifi` or `bluetooth`. NULL for the fleet, whose nodes do both |
| | `name` | What the source calls itself, such as the interface or the phone's model |
| | `capabilities` | What it reported it can do, as text, such as its bands |
| | `first_seen` | When the capture first heard from it |
| `observation` | `source` | The row's source. Never NULL |
| | `slot` | The node's slot, for the fleet's rows. NULL for any other source |
| | `freq_mhz` | The center frequency a Wi-Fi sighting was heard on. NULL for Bluetooth |
| | `raw_body` | A node record's own bytes. NULL for any other source |

- **The fleet is one `source` row.** `observation.slot` and the `node` table already name the
  node.
- **A band is read from `freq_mhz`, never from a channel number alone.** A 6 GHz channel number
  is also a 2.4 or 5 GHz one. Every Wi-Fi row carries the frequency, a node's included, from the
  channel the node reported.
- **`raw_body` is for a re-parse by wartui's own decoder**, so only a node's record goes there.
  Bytes in another format would be misread as one.
- **`rx_at` is when the sighting was heard** for a feed's row, and when it arrived for a node's.
- The change moves `store::SCHEMA_VERSION` once.

## What a source says about itself

A source reports its state as plain data, and each front end words it
(`.claude/rules/operator-text.md`):

| State | Meaning |
|---|---|
| Off | The operator has not turned it on |
| Running | It is delivering sightings |
| Waiting | The platform is holding it back, as Android does a Wi-Fi scan asked for too often |
| Refused | The platform denied it, as with a permission not granted |
| Absent | The host has no such radio |

A screen names a source as the operator knows it, "phone Wi-Fi" or "Pager Bluetooth", never by an
API or a chip.

## Bluetooth

A capture takes Bluetooth from one place: the fleet, or a host source. With a host source picked,
the front end sends the fleet `SetBluetooth(false)`, and the node that scanned Bluetooth goes back
to Wi-Fi. Two origins at once would cost the node and add little.

## In the export

Every source competes for a network's best signal and position. A network only a host source
heard is exported. Totals are kept per source beside the per-slot ones.
