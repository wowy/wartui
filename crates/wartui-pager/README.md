# wartui-pager

wartui on Hak5's WiFi Pineapple Pager: a capture drawn on the Pager's 480×222 screen with
[`pagerctl`](https://crates.io/crates/pagerctl), and steered with its buttons. It runs the same
capture as the terminal view, from `wartui_app::view::View`.

It reaches a wartui device over USB, on the Pager's USB-A port, or over Bluetooth, on the Pager's
own adapter. It also captures from the Pager's own radios [with no device](#with-no-device), or
runs the simulator. It uploads captures to WDGWars and WiGLE, exports them as WiGLE
CSVs, and deletes them.

## Installing

It needs Pager firmware 2.0 or later. Plug the device into the Pager's USB-A port, with the cable
to its DATA port, or [pair with it over Bluetooth](#over-bluetooth) once wartui runs.

1. Download a release's `wartui-pager-payload-vX.Y.Z.tar.gz`, or a CI run's
   `wartui-pager-payload-vX.Y.Z-N-g<commit>.tar.gz`: N commits after `vX.Y.Z`, at `<commit>`.
2. Unpack it on the computer: `tar -xzf wartui-pager-payload-*.tar.gz` makes `wartui/`.
3. Copy it to the Pager: `scp -r wartui root@<pager>:/root/payloads/user/reconnaissance/`.
4. Run wartui from the Payloads menu.

The `# Version:` line of the installed `payload.sh` names the build.

To build the payload, cross-build the binary as
[`wartui`'s manual](../wartui/README.md#building-for-32-bit-mips) says, then package it:

```sh
cargo +nightly zigbuild --release -Z build-std=std,panic_abort \
  --target mipsel-unknown-linux-musl -p wartui-pager
tools/pager/package.sh target/mipsel-unknown-linux-musl/release/wartui-pager dist
```

`package.sh` names the tarball for `WARTUI_RELEASE_TAG` when it is set, else for `git describe`
against the last release, so it needs the tags (`git fetch --tags`). It writes the payload's
`licenses.txt`: `licenses.txt` here, kept by hand, then the notices of the Rust crates the binary
links, which cargo-about 0.9.3 generates. Packaging fails without it:

```sh
cargo install --locked --features cli cargo-about@0.9.3
```

## Where things live

| What | Where |
|---|---|
| The payload | `/root/payloads/user/reconnaissance/wartui` |
| The config | `/root/.config/wartui/wartui.toml`: the payload sets `HOME` to `/root` |
| Captures and exports | `/root/loot/wartui` |
| The GPS receiver's saved database | `/root/.local/state/wartui/gps-aid`, one file per device |
| The Bluetooth pairings | `/root/.local/state/wartui/bluetooth-bonds.json`, readable by root alone, since it holds their keys |
| The WDGWars territories | `/root/.local/state/wartui/territories.db`, a cache ([§ "WDGWars territories"](#wdgwars-territories)) |
| The saved streets | `/root/.local/state/wartui/streets/`, a cache ([§ "Streets"](#streets)) |
| The streets saved for offline use | `/root/.local/state/wartui/streets/kept/<n>/`, an area each ([§ "Save for offline"](#save-for-offline)) |
| The open-source licenses | `/root/payloads/user/reconnaissance/wartui/licenses.txt`, shown by Settings on Home's last row |

## Running it

```sh
wartui-pager                                # over the link Home shows, or with no device
wartui-pager --sim 14                       # 0 to 14 simulated nodes instead
wartui-pager --config PATH                  # wartui.toml, as `wartui --config` reads it
wartui-pager --log-file PATH                # the only way to see transport logs on the Pager
```

`--hold-adapter` is the app's own: it starts itself with it to borrow the Pager's Bluetooth
([§ "Hak5's Bluetooth"](#hak5s-bluetooth)) and `pineapd`'s settings
([§ "Hak5's `pineapd`"](#hak5s-pineapd)), and logs that to the log file's name with `.adapter`
appended.

Every capture goes in `/root/loot/wartui`, the simulator's included, named as `wartui run` names
one. The time in the name is in the Pager's own time zone, as set on the Pager.

The payload takes the screen with `UI_TAKEOVER` and sets `PAGERCTL_EXTERNAL_TAKEOVER`, so the
binary leaves the screen to it. Over SSH, leave `PAGERCTL_EXTERNAL_TAKEOVER` unset so the binary
takes the screen itself.

A start over USB or Bluetooth waits on Connecting until the device announces itself, showing each
reason the link gives, and never goes on without it. Over USB with no device attached, it says to
check the cable goes to its DATA port. No capture file exists until the device answers. For a device
on another firmware, Connecting shows the fix (update it with `wartui update-device` on a desktop)
and keeps waiting, and B goes Home. A start [with no device](#with-no-device) has no Connecting.

A capture file that cannot be created shows Capture not started (`could not create the capture
file`), and so does a disk with under 256 MB free: `not enough space: 96 MB free, a capture needs
256 MB to start`.

Home's notice, above the hint, says why the last capture ended or did not start, or what a save
did. Home's items leave it two lines over Bluetooth and three over USB. A notice too long for its
lines opens as a page of its own, titled `wartui`, so its remedy is read whole, and A or B there
goes back to Home.

On Start, left and right pick the scan type: WiFi, or WiFi + BT, which adds Bluetooth to the scan
on the node the device picks. A starts the capture in the type shown. The scan type holds until the
capture stops: settings has no row for it, so to change it, stop and start again. The choice holds
while the app runs and is not saved, so the app opens on WiFi.

| Screen | D-pad | A | B |
|---|---|---|---|
| Home | up and down: move; left and right on Link: the one before or after, of USB, Bluetooth and None; on Start: pick the scan type | pick: Link (the next one), Pair device (over Bluetooth), Start (in the scan type shown), Map, Captures, Settings or Exit (with an upload sending, it asks first) | nothing |
| Exit confirm, an upload sending | nothing | exit, cutting the upload off | Home, on Exit; the upload goes on |
| Home's notice, too long for Home's lines | up and down: scroll | Home, on the same item, the notice gone | as A |
| Bluetooth, getting ready | nothing | nothing | Home, once the Pager's Bluetooth is given back |
| Pager, getting ready, for a USB capture, one with no device or Map | nothing | nothing | Home, once the Pager's settings are given back |
| Pair device, running | nothing | nothing | cancel, Home |
| Pair device, ended | nothing | Home; or forget the pairing and pair again, when the screen offers it | Home |
| Bluetooth, being given back | nothing | nothing | nothing |
| Connecting | nothing | nothing | Home |
| Capture not started | nothing | nothing | Home |
| Nodes | move between nodes | open the node | capture menu |
| Nodes, with no device | nothing | nothing | capture menu |
| Nodes, waiting for a GPS fix | nothing | start without a fix | capture menu |
| Node | up and down: the previous or next node | power-cycle it, after a confirm | nodes |
| Capture menu | move | pick: GPS, Map, Settings, Faults and notes, Stop capture | nodes |
| GPS | nothing | nothing | capture menu |
| Map, live | left and right: pan; up and down: tap to pan, hold to zoom ([below](#the-map)) | tap: follow the position again; hold 1 s: Save for offline ([below](#save-for-offline)) | capture menu |
| Map, a finished capture | as on the live map | tap: fit the whole trail; hold 1 s: Save for offline | the capture's actions |
| Map, from Home | as on the live map | tap: follow the position again; hold 1 s: Save for offline | Home, on Map, once the Pager's settings are given back |
| Save for offline | right: Saved areas | save, once the page has read what it takes; while a download runs, cancel it; once it ended saved or at 50 MB, or with nothing due, `ok`: the Map, as it was | the Map, as it was |
| Saved areas | up and down: pick an area | remove the pick, after a confirm; nothing while a download runs or before the areas are read | Save for offline, read afresh |
| Settings | up and down: row; left and right: change | apply and save | capture menu, nothing applied |
| Settings, from Home | up and down: row; left and right: change | apply and save, Home | Home, nothing applied |
| Settings, from Home, on Open-source licenses | up and down: row | the licenses page | Home, nothing applied |
| Open-source licenses | up and down: scroll a line; left and right: a page | Settings, as it was | as A |
| Faults and notes | up and down: scroll | nothing | capture menu |
| Stop confirm | nothing | stop | capture menu |
| Summary | nothing | upload this capture, after a confirm; with another upload in progress, say so, and again: show it | Home |
| Reading the captures | nothing | nothing | Home |
| Captures | move | row 1: upload every capture not yet uploaded, or as on the Summary with another upload in progress; rows 2 to 4: a delete, after a confirm; else the capture's actions | Home |
| Capture actions | move | Upload, Export, Map, or Delete after a confirm; Upload as on the Summary with another upload in progress | Captures, on the same row |
| Delete confirm | up and down: the DB only, or with its export, when the capture has one | delete | back, saying `not deleted` |
| Upload, preparing | up and down: scroll | nothing | cancel, back |
| Upload, confirm | up and down: scroll | send | cancel, back, saying `not uploaded` |
| Upload, sending | up and down: scroll | stop it, after a confirm, while captures remain after the one being sent; else nothing | back; the upload goes on |
| Upload, stop confirm | nothing | stop the upload after the capture being sent | the sending page, nothing stopped |
| Upload, ended | up and down: scroll | back; nothing when the upload ended with the stop confirm up | back |
| Exporting | nothing | nothing | nothing |
| Exported | up and down: scroll | Captures, on the same row | Captures, on the same row |

The capture's Nodes screen shows the unique AP count, the Bluetooth count beside it on a WiFi + BT
capture, smaller approximate AP counts for 2.4, 5 and 6 GHz at the right edge above the node cells,
a cell per slot in its node's color, and a line naming each node that is not ok, worst first. The
band estimates approximate distinct BSSIDs at the same precision as the overall AP count, using only
sightings with recognized frequencies. An unknown frequency can count only in the overall AP total.
Deduplication keys on the address alone, so a BSSID one source or node hears on a second band within
60 s usually counts only in the first. Heard by another source or node, or more than 60 s later, it
counts in each band, so band estimates can overlap and need not sum to the overall total. Its header
shows the link, the GPS receiver and which one it is (["GPS"](#gps) below), `pos none` while rows
get no position, the Pager's temperature as its About menu shows it, and its battery charge, green
above 30%, yellow down to 10%, red below. The capture menu shows the link, the scan, the planner and
the sightings beside its items. Under them, a row for each of the Pager's own radios scanning beside
the nodes, such as `Pager Wi-Fi 1,204` or `Pager Bluetooth 86`: its sightings in green while it
records, or in yellow why it does not (`waiting`, `not answering`, `radio off`, `not allowed`, `no
radio`), and `off` in gray when it is not turned on. `Pager Wi-Fi 1,204, 6 GHz off`, in yellow,
still records, but hears no 6 GHz ([§ "Pager Wi-Fi"](#pager-wi-fi)). Those rows take the place of the
node cells in a capture [with no device](#with-no-device). A radio's sightings count in the unique
counts and matching band estimate too. With only the nodes scanning there is no such row.

A capture started in WiFi shows no Bluetooth count or sightings on any screen. One started in
WiFi + BT shows 0 until it hears some.

The settings are the terminal's settings modal, less the API keys and excluded SSIDs, which are kept
as the file has them, with the Pager's own rows first: `screen` ("The screen" below), `territories`
("WDGWars territories" below), `streets` ("Streets" below), `map refresh` ("The map" below),
`offline radius` ("Save for offline" below), `saved streets` ("Streets" below), `Pager Wi-Fi`
("Pager Wi-Fi" below) and `Pager Bluetooth` ("Pager Bluetooth" below).
A row with nothing to change says why, in the terminal's words. Home's Settings opens with no
capture running, and holds only the Pager's own rows, then Open-source licenses, a page of the
payload's `licenses.txt`: the font's, the map data's and the Rust crates' licenses. A file missing
from the payload says to install the payload again.

| Rows | Changed on |
|---|---|
| `screen`, `territories`, `streets`, `map refresh`, `offline radius`, `saved streets`, `Pager Wi-Fi`, `Pager Bluetooth` | Home's Settings, or a capture's |
| every other row | a capture's Settings only. With no device, the device's rows read `no device` |

Each press that does something says so on the bottom line for 10 s.

A stopped capture opens its Summary. It shows the counts as the Nodes screen does, then what needs
your attention, in yellow: why the capture stopped itself if it did, any port that has not closed,
and whether the Pager's own Bluetooth or GPS may be off, or its Wi-Fi on 6 GHz alone. Under those, in
this order:

- the rows written, and the rows dropped, in yellow when there are any;
- the time it ran, as `time 0:42:17`, and its sightings;
- a line for each of the Pager's own radios it used, such as `Pager Wi-Fi 1,204 sightings`, in yellow
  with why when it ended `not allowed`, `radio off`, `no radio` or `6 GHz off`;
- the file's name.

When the warnings need the room, those lines go first, from the last, then the big counts move up
into the title line. A capture that did not close out cleanly has no counts to show. A uploads the
capture ([§ "Uploading and exporting"](#uploading-and-exporting)), and B goes Home.

With under 1 GB free, the nodes screen says `disk 812 MB free: the capture stops at 256 MB`. Under
256 MB the capture stops itself and opens the Summary: `stopped: disk nearly full, 254 MB free`, or
`stopped: disk full` after a write that found no room. The terminal's manual has the rules
([§ "When the disk runs short"](../wartui/README.md#when-the-disk-runs-short)).

A node deaf on a channel reads `deaf on 48`. A capture recalibrates it once, and Faults and notes
says `N10 was deaf on 48; recalibrated`, or `N10 still deaf on 48 after recalibrating: power-cycle
it from its node screen` when it is deaf again. The terminal's manual has the rule
([§ "A node deaf on a channel"](../wartui/README.md#a-node-deaf-on-a-channel)).

POWER is the firmware's.

## The map

Map on the capture menu shows the running capture's trail; Map on a capture's actions shows a
finished one's. Map on Home shows the position alone, with no capture, from a GPS receiver on the
Pager's USB-A port ([§ "GPS"](#gps)). The trail is colored by the networks heard along it, as the
phone colors it, edged in black so it reads over the streets ([§ "Streets"](#streets)). The live
map shows the position as a yellow dot ringed in black: the GPS fix, or the trail's last point while
the capture has none. A finished capture's map marks where the drive ended with a cyan dot, ringed
the same way. A trail that never moved more than a few meters, such as a capture
taken at a desk, shows as a small block where it stood.

| Button | Does |
|---|---|
| left, right | pan a third of the screen |
| up, down, tapped | pan a third of the screen |
| up, down, held | after half a second, zoom one step in (up) or out (down), then another every 0.7 s while held |
| A | live and from Home: follow the position again; finished: fit the whole trail |
| B | back where the map was opened from |

The map zooms in whole steps from 9, about 94 km across the screen, to 14, about 3 km; the ticks
at the bottom right show which step is lit. The live map opens on the position at step 12, about
12 km across, and follows it until a pan. A finished capture's map fits its whole trail at the
closest step that holds it. Map on Home opens at step 12 and follows the receiver's fix as the live
map does. A zoom keeps following the position; on a finished capture it leaves the fit.

The live map carries a black bar across the top with the drive's stats: `APs:` and the unique access
points, then `BT:` and the unique Bluetooth devices on a capture started in WiFi + BT, a pause
included, and at the right `GPS`, the Pager's temperature and its battery. `GPS` is green for a fix
at an HDOP of 2 or less, yellow for a weaker fix (2D, a higher or unknown HDOP, or a receiver gone
quiet) and red with no position or no fix. A finished capture's map and Map on Home have no bar.

The top line is empty while the map follows. On the live map it sits under the stats bar. It says:

| Line | When |
|---|---|
| `A: re-center` | after a pan, on the live map or Home's |
| `A: whole trail` | after a pan or a zoom, on a finished capture |
| `no position yet` | before the first position, on the live map or Home's |
| `this capture is unreadable` | the capture cannot be read, as when another wartui build wrote it |
| `no positions in this capture` | a finished capture has no row with a position |
| `plug a gps receiver into the USB-A port` | from Home, until a receiver is found |
| `the Pager's gps unreadable` | from Home, when one is found and cannot be read |

The scale bar is at the bottom left. Between it and the zoom ticks, a line says what the WDGWars
territories wait on ([§ "WDGWars territories"](#wdgwars-territories)).

The trail is read only while the map is up, every two seconds on a running capture.

`map refresh` sets how often a map redraws, at most, as the position, the trail and the stats bar
change. Each redraw shows the newest of them. A button redraws the map at once at any setting, and
so do streets and territories as they arrive and a download's progress. A lower rate uses less of
the CPU ([what a bench measured](../../docs/pager-findings.md#the-maps-redraws-at-each-map-refresh--bench-2026-12-23)).
How much battery it saves has not been measured.

| `map refresh` | `[pager] map-refresh` in `wartui.toml` |
|---|---|
| `1 a second` | `"1hz"` |
| `2 a second` | `"2hz"` |
| `4 a second` | absent, or `"4hz"` |

Map on Home reads the GPS receiver at this rate too, but moves no faster than the receiver's own
fixes.

The row is on Home's Settings and on a capture's. A on either Settings puts it in force at once, and
saves it.

## WDGWars territories

Every map, live, finished or from Home, shows WDGWars territories under the trail and the position
while a WDGWars key is set under `[api-keys]` in `wartui.toml` and the settings' `territories` row
is `on`. The row is on Home's Settings and on a capture's.

- **What the Pager fetches**: the territories around the map's view, one request at a time, only
  while a map is up. It sends the key as an upload does. With no key, or the row `off`, it neither
  fetches nor reads the cache.
- **What it keeps**: the territories fetched stay on the Pager in
  `/root/.local/state/wartui/territories.db`. It is a cache, not a capture: no upload or export
  takes it. A fetch trims it to the territories near the view.
- **When it asks again**: a territory the Pager holds is asked for again once it is 3 h old, while
  a map shows it. A failed fetch waits a minute before the next.
- **With no network**, every territory the Pager holds, whatever its age.

| Zoom | Draws |
|---|---|
| 9, 10 | each held cell filled in its gang's color at half brightness, a gang's adjacent cells in a row as one block |
| 11, 12 | each held cell alone, filled at half brightness and outlined in its gang's color, and unheld cells outlined by a dark gray grid |
| 13, 14 | as 11, with the fill dimmer, so the streets over it read |

Where the Pager holds no territories, nothing is drawn, not even the grid.

| Line | When |
|---|---|
| `WDGWars refused the key; check wartui.toml` | the site refused the key |
| `too many territories to draw; zoom in` | the view holds more cells than the Pager draws in time |
| `fetching territories` | a fetch runs |
| `WDGWars not reached; showing saved` | the last fetch reached no site: the map shows the cache |
| `territories not updated; showing saved` | the last fetch failed otherwise: the map shows the cache |
| `no territories held here yet` | the view's territories are fetched, and no one holds a cell in it |

| `territories` | `[pager] territories` in `wartui.toml` |
|---|---|
| `on` | absent, or `true` |
| `off` | `false` |

A on either Settings puts the row in force for the next map, and saves it.

## Streets

Every map, live, finished or from Home, draws streets under the territories' outlines, the trail
and the position while the settings' `streets` row is `on`, as it is by default: OpenFreeMap's
street tiles, from OpenStreetMap's data.

- **What the tile host sees**: the Pager's IP address and which tiles the map views, which says
  roughly where the Pager is. It is asked only while a map is up, for the tiles on the screen,
  nearest its middle first, one at a time. Every request names wartui and its version, as
  OpenFreeMap asks.
- **The saved streets**: the tiles the map has shown stay on the Pager in
  `/root/.local/state/wartui/streets/`, gzipped, up to the size the `saved streets` row sets,
  100 MB by default. Past it, the tiles shown longest ago go first. A saved tile draws whatever its
  age; one older than 30 days is asked for again while the network allows, and the saved one draws
  until then. A request that reaches no host holds every request for a minute; a tile the host
  refuses or sends broken waits a minute alone, and the rest still come. With no network, the map
  draws the saved tiles, and nothing where none is saved.
- **The log**: each request reaching the network logs one line, `map request: tile from
  tiles.openfreemap.org` (or `metadata` for the tiles' index, once a day, and a minute after it
  fails), naming its kind and host and never its tile. A failure logs one line in the same terms,
  once until a request succeeds.
- **Attribution**: while streets are on the screen, the map shows the short form above the zoom
  ticks, `(c) OpenStreetMap`. The full credit the data's license asks for is this one:
  `© OpenFreeMap © OpenMapTiles © OpenStreetMap contributors`. The Pager's licenses page gives it
  too, with the license (Settings from Home → Open-source licenses).

| Zoom | Draws |
|---|---|
| 9 | water, rivers, motorways, trunk and primary roads |
| 10 | as 9, and secondary roads |
| 11, 12 | as 10, and tertiary roads and rail |
| 13, 14 | as 11, and minor roads, service roads and tracks |

Water is blue, the roads white and light gray: motorways white, then the major roads, minor roads
and rail, each a darker gray.

| Zoom | Motorways and major roads | Minor roads | Rail and rivers |
|---|---|---|---|
| 9 to 12 | 2 px | — | 1 px |
| 13 | 3 px | 1 px | 1 px |
| 14 | 3 px | 2 px | 1 px |

A map draws every street its zoom allows up to 8,000 lines and spans, well past a dense city's
view. A view denser still leaves out whole tiles' least important streets, the tiles farthest from
the middle of the screen first: minor roads, then rail and rivers, then secondary and tertiary
roads and water. Motorways and trunk and primary roads always draw. What a view leaves out holds
until the map moves a quarter of the screen, zooms, or gains or loses a tile, so a map following
the position does not flicker at its edges.

To see how long the Pager takes to paint the map, run with `RUST_LOG=debug` and `--log-file`: each
frame logs a `frame painted` line with its item count and milliseconds, and nothing of where it is.

| `streets` | `[pager] streets` in `wartui.toml` |
|---|---|
| `on` | absent, or `true` |
| `off` | `false` |

The row is on Home's Settings and on a capture's. A on either Settings puts the row in force at
once, and saves it. Turned off, the saved streets are deleted, and the streets saved for offline use
with them.

| `saved streets` | `[pager] saved-streets` in `wartui.toml` |
|---|---|
| `50 MB` | `"50MB"` |
| `100 MB` | absent, or `"100MB"` |
| `200 MB` | `"200MB"` |

The row is on Home's Settings and on a capture's. A on either Settings puts it in force at once, and
saves it: a smaller size trims the saved streets to it at once, the tiles shown longest ago first.
The streets saved for offline use are outside it.

## Save for offline

The Pager rarely has a network on a drive, so the streets and territories of a drive's area can be
fetched before it, on any network. Hold A for a second on any map, live, finished or from Home, to
open Save for offline around the map's center, wherever it is panned. A map with no center yet, such
as Home's before a fix, says `no position, so nothing to save`. B goes back to the map as it was.

The page says what a download takes, what is saved now, and what saving here does to the areas
saved:

| Line | Says |
|---|---|
| `within 80 km (50 mi) of the map's center` | the circle, from the `offline radius` row |
| `streets: zoom 9-13, 12 of 996 to fetch` | the zooms, and the tiles the Pager lacks fresh: `996 tiles to fetch`; `0 of 996 to fetch` when the Pager holds the rest, which a download links in; `996 tiles, up to date` when the area saving here replaces holds them all; or `off in Settings` |
| `territories: 12 requests` | the WDGWars requests, `up to date`, `no WDGWars key in wartui.toml`, or `off in Settings` |
| `saved now: 3 of 5 areas, 112.4 MB` | the areas saved and their size, or `nothing` |
| `saving here adds an area` | what saving does: adds an area; `replaces the area saved 3 days ago`, the one near here; `5 areas saved; saving here replaces the oldest, saved 12 days ago`; or `not enough space: 280 MB free, saving needs 319 MB`, and A starts nothing |

A starts the download, once the page has read what it takes: until then the hint reads
`B back  > areas`. It runs whatever the screen, until it ends or the app exits, and the map's bottom
line shows it: `saving territories: 3 of 12`, then `saving for offline: 340 of 2,480`, the
tiles fetched of those to fetch. Holding A
on a map opens the page with its progress, and A there cancels it. Once it ends, the page for its
area and the map's bottom line say how, the line for 10 s or until the next pan or zoom. A page
around another center, or at another radius, offers its own download:

| Line | The download |
|---|---|
| `saved for offline: 2,480 tiles, territories` | saved everything planned |
| `saved 1,200 of 2,480 tiles; stopped at 50 MB` | stopped at OpenFreeMap's byte cap |
| `download stopped: no network` | reached no host |
| `stopped: key refused; check wartui.toml` | WDGWars refused the key |
| `download stopped by WDGWars; try later` | WDGWars answered otherwise |
| `download stopped by the map server; try later` | the tile host refused it, or answered no tiles |
| `download not saved; check the free space` | could not save the tiles |
| `download canceled; saved areas unchanged` | was canceled, or the streets turned off |
| `download stopped: not enough space on the Pager` | found too little free space to start |

Once the page shows a download that ended saved or at 50 MB, or the area near here and the
territories both up to date, its hint reads `B back  A ok  > areas`, and A goes back to the map as B
does: a download would fetch nothing new. After any other end, A starts a new one. Holding A on a
map again opens the page afresh.

Right on the page opens Saved areas, which reads the areas as it opens and says
`reading the areas...` until they are in: a row an area, newest first, measured from the page's
center, such as `saved 3 days ago, 80 km, 31.2 MB, here` or
`saved 10 days ago, 80 km, 12.0 MB, 120 km away`: its age, its radius, its size, and `here` when the
center is near the area's own. A on an area asks
`Remove this area?`, and A again deletes its tiles; B backs out. While a download runs, nothing is
removed and the page says `an area can be removed once the download ends`. B goes back to Save for
offline, which reads the areas afresh.

- **Five areas**: the Pager saves up to five areas, one a download. A download whose center lies
  within a quarter of an area's radius of that area's center replaces that area, whatever the new
  radius. Any other download adds an area, and with five saved it replaces the one saved longest
  ago. Either replacement happens only once the new download ends saved or at 50 MB, so one that
  fails leaves all five. Five full areas hold 250 MB, beside the `saved streets` cap.
- **Room for a capture**: a download of streets starts only with 319 MB free, the 256 MiB a capture
  needs to start and a whole area's 50 MB. A download of territories alone needs no more than a
  capture does.

- **The limits, and why**: OpenFreeMap's terms allow one download the operator starts, of at most
  3,000 tiles and 50 MB, made with at most four requests at once. So a download plans the zooms the
  map draws, 9 to 14, over the circle's box, and the top zoom falls until the plan fits 3,000 tiles:
  a wider circle keeps less detail. It asks for three tiles at a time, lower zooms first and nearest
  the center first, so a download cut short holds the whole area from afar and the center's detail,
  less perhaps a few tiles still being fetched. The map's own fetch may run beside it: four requests
  at most. It asks for a tile only while that tile and those being fetched fit under 50 MB, and
  drops one that would pass it, so a saved area never holds more.
- **The territories** come first, for the whole circle, and only with a WDGWars key and the
  `territories` row on. Meanwhile the map's own territories wait, so WDGWars sees one request at a
  time.
- **What ends it**: no network ends it. A tile answered 429, 403 or 401 ends it at once, since
  the host has said stop. A tile not found, a 5xx, a body cut short, or an answer that is no tile,
  such as a captive portal's page, is skipped and counted, and not asked for again; three in a row
  end the download, as `download stopped by the map server`.
- **The offline streets** sit in `streets/kept/`, an area a directory, apart from the saved streets,
  so the `saved streets` trim never takes them. A map draws a saved tile first, else one from the
  newest area that holds it. A download fills its own directory and becomes an area, or replaces
  one, only once it ends saved or at 50 MB with at least one tile saved; one that fails, is refused
  or is canceled leaves every area, and so does one whose swap fails or is cut short: the area it
  replaces goes back in place, at once or at the next launch. Turning `streets` off deletes them
  all.
- **Fresh tiles are not fetched again**: a tile the Pager holds, in an area or the `saved streets`,
  no older than 30 days, the map's own refresh age, goes into the download from that copy, its age
  with it, from any area. So a second download of an area asks only for the tiles it lacks or that
  passed 30 days, and a download around a drive's saved streets fetches only the rest. The 50 MB
  counts every tile the area holds, the reused ones too.
- **The log**: one line as a download starts and one as it ends, `keep for offline started: streets
  zoom 9-14, 2480 tiles, 12 to fetch, area 2 of 5, adds, territories 12 requests`, with how it ended
  and the tiles kept, reused, fetched and skipped, the requests and the bytes. Each request logs its
  own `map request:` line, and a removal logs the area's number. None names a place or a tile.

| `offline radius` | `[pager] keep-radius` in `wartui.toml` |
|---|---|
| `80 km (50 mi)` | absent, or `"80km"` |
| `160 km (100 mi)` | `"160km"` |
| `400 km (250 mi)` | `"400km"` |

The row is on Home's Settings and on a capture's. A on either Settings puts it in force for the next
download, and saves it.

## GPS

Two receivers can place rows, tried in this order for each one:

1. **The device's own**, while it has a fix.
2. **A USB receiver on the Pager's USB-A port**, whenever the device's has none: it is still looking
   for satellites, has lost them, or the device has no receiver or is disconnected.

The device's last fix places rows until it is 5 s old, then the USB receiver's does. Once the device
has a fix, wartui closes the USB receiver's port, and searches for it again when the fix is lost.

With no device, the USB receiver places every row.

Over Bluetooth, and with no device, the USB-A port is free for the receiver. Over USB the device is
in it, so a receiver needs a USB hub there, carrying both. Any NMEA receiver that shows up as a
serial port will do, at 4800 to 115200 baud. Only what is on the USB-A port, or on a hub in it, is
ever opened. wartui writes nothing to a port while it searches, and sets the rate of the receiver it
settles on (below). The simulator's captures read no receiver.

It can be plugged in during a capture. Pulled out, its last fix places rows until it is 5 s old, and
plugged back in, it is found again. Rows with no position are still written.

Map on Home reads the same receiver with no capture, and needs no device. The search starts once
`pineapd` is off the port ([§ "Hak5's `pineapd`"](#hak5s-pineapd)) and stops as B leaves the map.

The screens say which receiver they show:

| Where | The device's | The USB receiver |
|---|---|---|
| Nodes header, and the GPS screen's title | `gps ok, 8 sats on device` | `gps ok, 8 sats on /dev/ttyUSB0` |
| The wait for a fix | `gps: searching on device` | `gps: searching on /dev/ttyUSB0` |
| The GPS screen's port row | `port device` | `port /dev/ttyUSB0 @ 115200` |

They show the one placing rows. With neither, they show the device's while it sends anything, else
the search of the USB-A port. Text too long for the header is cut with `...`, and never `pos none`.

The settings' `gps update rate` sets the receiver read, the device's or the USB one, from 1 to 5
fixes a second. wartui writes it to a USB receiver once the receiver speaks on each open of the
port, and whenever the row moves, for a u-blox (6 to M10), a MediaTek or an Airoha receiver, such as
Quectel's LC29H. Any other keeps its own rate. A slow line holds the rate lower, and lower still
while the GPS screen is open, since its satellites share the line: 2 Hz at 4800 baud, and 1 Hz there
or at 9600 with the screen open. A u-blox on its own USB, with no serial chip, has no line to share,
so it runs at the rate set.

The GPS screen's last row is the rate the receiver runs at, from the times of its own fixes:
`rate 5 Hz`, or `rate -` before two fixes in a row. Once it has run below the rate it was set to for
5 s, the row names that rate too: `rate 1 Hz, asked 5 Hz`.

## Over Bluetooth

Home's Link picks how the device is reached: USB, the default, or Bluetooth. Its third choice, None,
is a capture [with no device](#with-no-device). The choice is saved to the config file as you move
off Link, USB or Bluetooth as `[device] link`.

1. Put Link on Bluetooth. Pair device appears below it.
2. Power the device on, or power-cycle it. It takes a new pairing for 2 minutes after power-up.
3. Pick Pair device. It finds the device, pairs, and checks that the device kept the pairing:
   `paired with 9D:6C`, the two octets on its label.

Once paired, either start works as it does over USB, with the USB-A port free for a
[GPS receiver](#gps). Pairing is done once per device. With several devices near, the one last used
is meant, else it asks to power off the others.

When the device did not answer, it may have forgotten this Pager, or a computer may hold it over
USB. The screen then offers `A: forget the pairing and pair again`. Power-cycle the device first.

Getting the Pager's Bluetooth ready takes some seconds before each pairing and each capture, and so
does giving it back after. Each has a screen that says so.

## With no device

The Pager can capture from its own radios alone. A wartui device hears more, so this is for a
drive without one.

1. In Home's Settings, set `Pager Wi-Fi` to `all channels` or `prefer 6 GHz`. For Bluetooth, turn
   `Pager Bluetooth` on too. Both are off by default.
2. Put Home's Link on None.
3. Plug a GPS receiver into the USB-A port, and pick Start.

| Start | Needs | Records |
|---|---|---|
| WiFi | `Pager Wi-Fi` not off | the networks [`Pager Wi-Fi`](#pager-wi-fi) takes |
| WiFi + BT | that, and `Pager Bluetooth` on | those, and what [`blue5`](#pager-bluetooth) hears |

With one of them off, the start stays on Home and says which row to turn on.

- **Nothing connects.** The Pager's settings are made ready as for a USB capture, and given back
  after it ([§ "Hak5's `pineapd`"](#hak5s-pineapd)). Then the capture runs at once.
- **Positions come from the receiver on the USB-A port** ([§ "GPS"](#gps)). The scan waits for its
  fix, and A starts without one.
- **The screens say `no device`.** The Nodes screen shows a line for each of the Pager's radios,
  with its sightings or why it has none, and what is scanned: `scan wifi` or `scan wifi + bt`. It
  shows no node cells.
- **The capture is a real one.** It uploads and exports as any other does. Its file records that it
  had no device.
- **It is only ever your choice.** With Link on USB or Bluetooth, a device that does not answer is
  waited for.

| Link | `[pager] device` in `wartui.toml` | `[device] link` |
|---|---|---|
| `USB`, `Bluetooth` | absent, or `true` | `"usb"` or `"bluetooth"` |
| `None` | `false` | left as it was |

`wartui run` takes no notice of `[pager] device`: it always needs a device.

## The screen

The Pager dims its screen after 15 s without a button and turns it off after 60 s, unless its own
settings say otherwise. The settings' first row, `screen`, keeps it on while wartui runs:

| `screen` | `[pager] screen` in `wartui.toml` | What the screen does |
|---|---|---|
| `normal` | absent, or `"normal"` | what the Pager does on its own: dims, then turns off |
| `awake, dimmed` | `"awake-dimmed"` | stays on at the Pager's own dim level |
| `awake, full` | `"awake-full"` | stays on at the Pager's own brightness |

Both levels are the ones in the Pager's own settings. `awake, full` is the brightness set there, not
the most the screen can do, and wartui never raises the screen above what the Pager gives it.
`awake, dimmed` stays dimmed when a button is pressed.

A applies the row at once and saves it, on Home's Settings or a capture's. A saved value holds from
wartui's launch, on Home and Captures too. wartui changes none of the Pager's own settings.

**POWER still turns the screen off**, and wartui leaves it off. The next button brings it back, and
`awake, dimmed` returns to its level within half a second, or within 4 s when the button follows
POWER at once.

On Exit or a stop signal the Pager's own dimming comes back, and `awake, dimmed` gives back the
level it replaced. After a `kill -9` nothing is given back: the Pager dims the screen within 15 s
and turns it off within 60 s, and the next button lights it at full brightness. A button pressed
before that dim leaves the screen at the dim level until the Pager next dims it or turns it off.

Keeping the screen on uses more of the battery. How much has not been measured.

## Pager Wi-Fi

The Pager's own Wi-Fi can scan beside the nodes, or [with no device](#with-no-device), and it hears
6 GHz, which the nodes cannot. The
settings' `Pager Wi-Fi` row picks what a capture takes from it:

| `Pager Wi-Fi` | `[pager] wifi` in `wartui.toml` | A capture takes |
|---|---|---|
| `off` | absent, or `"off"` | nothing |
| `all channels` | `"all-channels"` | every network `pineapd` hears, on 2.4, 5 and 6 GHz |
| `prefer 6 GHz` | `"prefer-6ghz"` | what `pineapd` hears with the Pager's 6 GHz radio held to 6 GHz |

It is off by default. Change it on Home's Settings or a capture's. A saves the row, and it holds
from the next capture: a running one is left as it started.

wartui reads what Hak5's `pineapd` hears, once a second. Its rows are stored under the Pager's own
source and placed as the nodes' are. A network both hear is stored under each. Reading costs the
Pager's daemon about 5 to 6% more of the processor.

**All channels changes nothing on the Pager.** `pineapd` hops each radio's bands as Hak5 set them:
by default `wlan1mon` hops 95 channels across 2.4, 5 and 6 GHz, 200 ms each, so a 6 GHz channel
comes round every 20 s.

**Prefer 6 GHz holds the radio that hears 6 GHz to 6 GHz for the capture**, so a 6 GHz channel comes
round in about 12 s. The capture sets that interface's bands, `pineapd.wlan1mon.bands`, to `6` in
the restart that turns `pineapd`'s GPS off, and gives the value back when it ends
([§ "Hak5's `pineapd`"](#hak5s-pineapd)). **Hak5's own recon, alerts
and handshake capture lose 2.4 and 5 GHz on that radio meanwhile.**

The Pager's other radio, `wlan0mon`, hears 2.4 GHz alone. It keeps its bands, and the capture takes
what it hears. The capture loses the Pager's 5 GHz, unless another adapter on the Pager hears it.

**That radio stays on one channel while the Pager's Wi-Fi client interface, `wlan0cli`, is up**,
connected or not. Turning client mode off in the Pager's own settings can leave the interface up. To
let the radio hop all of 2.4 GHz, take it down over SSH, by USB, since this drops the Pager's Wi-Fi:

```sh
ip link set wlan0cli down
```

Nothing is saved: a reboot brings the interface back, and the Pager reloading its Wi-Fi settings can.
`logread | grep INTERFACE` ends with `channel hopping re-enabled` when `wlan0mon` hops.

An interface that is disabled, does not hop or does not list `6` is left as it is.

**`Pager Wi-Fi 1,204, 6 GHz off` means that no radio that is on hears 6 GHz**, in either mode:
`wlan1mon` is disabled, is gone, or has no 6 GHz among its bands. 6 GHz is the main thing the
Pager's Wi-Fi adds, since the nodes hear only 2.4 and 5 GHz. The capture carries on with the radios
that are on, and its count still rises. Turn 6 GHz on in the Pager's own settings, under Settings →
Network → 6 GHz. The capture looks again every 10 s, and the line then clears.

`prefer 6 GHz` holds the radio to 6 GHz only from a capture's start. After you turn the radio on
during one, a 6 GHz channel comes round every 20 s until the next capture, as in `all channels`.

The capture menu's `Pager Wi-Fi` line says `radio off` when every interface `pineapd` runs is
disabled or its daemon does not answer, and `no radio` when none of them is on a radio.

## Pager Bluetooth

The Pager's own Bluetooth can take a WiFi + BT capture's Bluetooth, so every node scans Wi-Fi. A
WiFi + BT capture [with no device](#with-no-device) has no other. **It
is off by default, and an option, not the main way.** A device with external antennas hears more: at
a desk the Pager heard 89 of the 108 addresses a node heard, 14 dB weaker at the median
([`docs/pager-findings.md`](../../docs/pager-findings.md)).

| `Pager Bluetooth` | `[pager] bluetooth` in `wartui.toml` | A WiFi + BT capture's Bluetooth comes from |
|---|---|---|
| `off` | absent, or `false` | one of the nodes |
| `on` | `true` | the Pager, and the nodes scan Wi-Fi alone |

Change it on Home's Settings or a capture's. A saves the row, and it holds from the next capture: a
running one is left as it started. A WiFi capture takes no Bluetooth from either.

- **Over USB, and with no device**, wartui reads what Hak5's `blue5` hears, once a second. It
  changes nothing on the Pager.
- **Over Bluetooth**, the capture has borrowed the adapter for its link
  ([§ "Hak5's Bluetooth"](#hak5s-bluetooth)), and wartui listens on it for half of the time while
  the link is up. It hears nothing while the link is down.

In such a capture the menu's scan line reads `scan wifi`, which is what the nodes scan, with the
`Pager Bluetooth` line under it. With no device it reads `scan wifi + bt`.

It records Bluetooth LE alone, as the nodes do. Its rows are stored under the Pager's own source and
placed as the nodes' are.

**A Pager that hears nothing does not hand Bluetooth back to the nodes.** The capture menu's `Pager
Bluetooth` line says why: `radio off` when `blue5` does not scan or does not answer, or the adapter
failed, and `waiting` while the link is down. Turn the row off and start the capture again to use a
node.

## Stopping

Stop capture, then Exit, is the way out. The firmware's B stop does not reach the app while it
holds the screen, for a press or a long hold.

A stop signal stops the capture as Stop capture does, and exits. The payload passes the
firmware's on and waits for the app, so a stop from the firmware still commits the capture. The
process exits non-zero when a capture does not stop cleanly. Over Bluetooth, a stop signal does not
wait for the Pager's Bluetooth or `pineapd`: a process of its own gives them back in the seconds
after the app has gone.

## Uploading and exporting

The Summary's A uploads the capture that just stopped, and its upload pages return to the Summary. B
on the confirm says `not uploaded` there. Captures, on Home, holds every capture. It says `reading
the captures...` while the loot is read, and B there goes Home. Its first row uploads every capture
not yet uploaded; any other row opens that capture's actions, Upload and Export.

**A capture is uploaded after it ends**, so the capture menu has no upload. One cut off by a crash
or a power loss can be uploaded too. Each site is sent a capture once: a capture both sites have reads
`WDGWars already uploaded 12-05 15:02 (job 42)`, and "Upload all new" leaves it out.

An upload goes on with its page closed, after B while it sends, and while a new capture runs. No
other upload starts meanwhile. A on an upload item says `another upload is in progress; press A
again to see it`, and A while that shows opens its page. The page gives the date of each capture it
sends.

Under the date, each site's line counts what has been sent, `WDGWars sending 9.2 / 18.4 MB`. Once
the whole file has gone it reads `WDGWars sent 18.4 MB, waiting for confirmation`, for up to a
minute. A later capture's sites read `WDGWars waiting (9.2 MB)`.

**Exit ends an upload that is still sending**, so it asks first, `Exit now?`, with how many more
captures won't be sent. B goes back to Home and the upload goes on. If the upload ends while it
asks, Home comes back with its notice and nothing exits. The capture being sent as the app ended has
no record of it, so uploading it again sends it whole, whatever the site had already taken. A stop
signal ends an upload too, and does not ask.

A on the sending page stops an "Upload all new" while captures remain after the one being sent. It
asks first, `Stop uploading?`, with how many captures won't be sent. The capture being sent
finishes, and the page says `stopping after this capture` until then. If the last capture starts
or the upload ends while it asks, the upload's page comes back and nothing stops.

The keys are read from the config file (`--config`) at each upload, so a change takes effect on
the next one. They are not edited on the Pager. Put them under `[api-keys]`: `wdgwars`, and
`wigle-name` with `wigle-token`. A site with no key is left out, and with none the page says where
to add them, naming the file read: `--config`'s, else the default `wartui.toml`.

An upload asks once, on a confirm that shows what each site would take, and sends on A. For WDGWars
that is the sightings and the rows they fold into (`WDGWars  812,345 sightings  81,234 deduped`).
WiGLE is sent every sighting with a position (`WiGLE  143,789 sightings  no dedup`). A line under
the site says how many rows are cell towers, when any is (`120 rows from cells`). "Upload all
new" asks once for every capture. Nothing is sent before A. B on the confirm drops the upload. One
that ends with its page closed says so on a notice: `upload finished`, `upload: WiGLE failed`, or
`upload stopped: 2 captures not sent`. Captures then shows each site's new last upload, at once or
when you return to it. On Captures and the Summary, a notice stays until A or B. A `--sim` capture
holds test data and is never uploaded.

An upload ends once each site has queued its file. WDGWars imports it later, so its line reads
`WDGWars job 42 queued: import shows on wdgwars.pl`, and the import shows on the site.

An upload builds each site's files in a directory of their own in `/root/loot/wartui`, beside the
captures, as `wartui-2026-12-05-14-30-07.wigle.csv.gz`, and deletes each once it is sent or the
upload is dropped, then the directory. Exit while an upload prepares stops it and waits up to 10 s,
on `stopping the upload...`, for it to delete its files. A stop signal, or an exit while an upload
sends, leaves that directory, named `wartui-2026-12-05-14-30-07.<number>.upload`. The payload's next
launch deletes it, and names one it cannot delete in the log (`--log-file`). Past 35 MB of CSV a
site's upload is split into several files, sent in turn: the confirm says `in 3 uploads` under the
site, and a site's sending line names the part, `WDGWars 2/3 sending 9.2 / 18.4 MB`. Once the site
has ended, each part gets a line naming its job or transaction (`1/3 WDGWars job 41 queued: …`),
then `WDGWars 3/3 sent`. A part that fails ends that site's upload with nothing recorded, so a retry
sends every part again. SQLite's temporary files for an export or an upload go there too, on the
eMMC, not in the Pager's RAM-backed `/tmp`. A `SQLITE_TMPDIR` set in the payload's environment
overrides that for SQLite. `crates/wartui/README.md` § "Uploading" has each site's rules and what
its replies mean.

Export writes the capture's WiGLE CSV beside it, gzipped, as `wartui-2026-12-05-14-30-07.csv.gz`,
leaving out the excluded SSIDs. Past 35 MB of CSV it is split into `-1`, `-2` files, as an upload
is. The page shows the sightings and the rows they fold into, how many are cell towers when any is,
then each file's path to copy off with `scp`. It refuses to write over an export that is there:
`already exported`. It refuses, too, when the first split name is there, even for an export that
would not split.

### Deleting

Captures' rows 2 to 4, under "Upload all new", delete from the loot, and a capture's actions end
in Delete. Each asks first, and B backs out with `not deleted`.

| Row | Deletes |
|---|---|
| Delete DBs | every capture's `.db`, `-wal` and `-shm`; the exports stay |
| Delete exports | every export in `/root/loot/wartui`; the captures stay |
| Delete all DBs + exports | both |
| a capture's Delete | its `.db`, `-wal` and `-shm`, and its export only when "Delete DB and its export" is picked and the `.db` went |

An export delete takes every `.csv.gz` export in the loot, an earlier scan's whose capture is
already gone included, and its confirm says so in yellow. A capture's own confirm starts on
"Delete DB only". No delete touches an upload's `.upload` directory. A delete is refused while an
upload is under way or a canceled one is still stopping (`an upload is running: nothing
deleted`), since the upload reads its captures. After a delete the list is read again, with what went on the notice line:
`deleted 7 captures, 4 exports`.

## Hak5's `pineapd`

`pineapd` reads a GPS on the USB-A port by default, and takes a share of the stream of whatever is
there, the device or a GPS receiver. A capture, over either link or with no device, turns its GPS
off (`uci set pineapd.@pineapd[0].pineapgps=0`), and in `prefer 6 GHz` holds its 6 GHz radio to
6 GHz ([§ "Pager Wi-Fi"](#pager-wi-fi)), with one restart before the link opens or the scan starts.
When the capture ends it sets the values it read back and restarts `pineapd` again. Map on Home
turns its GPS off the same way as it opens, and back as it closes. Neither change is committed, so a
reboot restores them. A pairing leaves `pineapd` alone.

The process that borrows the Pager's Bluetooth (below) makes these changes for every capture, over
USB and with no device too, and for Map on Home, so they come back however the app ends, a `SIGKILL`
included. With no Bluetooth its screens read `getting the Pager ready...` and `giving the Pager's
settings back...`. A capture or Map on Home started while an earlier one's are still being given
back waits for them.

**Saving a `pineapd` change during a `prefer 6 GHz` capture saves the narrowed bands too**, from
Hak5's web interface or with `uci commit` over SSH. Giving back puts the old value in its place and
runs `uci commit pineapd`, which saves the GPS's value with it. It does not when `pineapd` has other
unsaved changes, which that would save as well: then the app says that the Pager's own Wi-Fi may
stay on 6 GHz alone, and leaves the old value unsaved, for the next save of those changes to save
too. The next capture starts as usual.

To restore them by hand, with no wartui running, when `uci get pineapd.@pineapd[0].pineapgps` reads
`0` or `uci get pineapd.wlan1mon.bands` reads `6`. The commit saves every other `pineapd` change that
`uci changes pineapd` lists:

```sh
uci set pineapd.@pineapd[0].pineapgps=1
uci set pineapd.wlan1mon.bands=2,5,6       # Hak5's default
uci commit pineapd
/etc/init.d/pineapd restart
```

## Hak5's Bluetooth

Hak5's `blue5` scans on the Pager's one Bluetooth adapter, and the kernel's driver for it carries no
data to a device ([`docs/pager-findings.md`](../../docs/pager-findings.md)). A pairing or a capture
over Bluetooth borrows the adapter: it points `blue5` at one that is not there
(`uci set blue5.main.hci=1`, left uncommitted) and restarts it, then unbinds the kernel's driver.
**Hak5's own Bluetooth scanning stops meanwhile.** A capture over USB or with no device leaves the
adapter alone, and reads what `blue5` hears on it when `Pager Bluetooth` is on
([§ "Pager Bluetooth"](#pager-bluetooth)). A
Bluetooth capture changes `pineapd` too, last, and gives it back last (above).

The app starts a second process, `wartui-pager --hold-adapter`, which makes those changes and undoes
them when the app ends, however it ends: Stop capture, a crash, or the firmware's `SIGKILL`. Giving
back takes a few seconds, so that process can outlive the app. It writes what it changed to
`/tmp/wartui-pager.adapter`, and should it die too, the app gives it all back at its next give-back
or its next launch. A reboot restores everything, unless a borrowed setting was saved.

**Saving a `blue5` change during a pairing or a capture saves the borrowed setting too**, whether from
Hak5's web interface or with `uci commit` over SSH. Giving back puts the old value in its place and
runs `uci commit blue5`, wartui's only commit to `blue5`. It does not when `blue5` has other
unsaved changes, which that would save as well: then the app says that the Pager's Bluetooth may
stay off, and leaves the old value unsaved, for the next save of those changes to save too. The next
capture starts as usual. A reboot before the adapter is given back leaves the borrowed setting saved. Restore it by
hand for both.

To check by hand, `uci get blue5.main.hci` reads `0` and `ls /sys/bus/usb/drivers/btusb` lists
the adapter, as `1-1.2:1.0` or the like. To restore it by hand, with no wartui running:

```sh
# The adapter is the USB device whose interface 0 is Bluetooth's, class e0.
for d in /sys/bus/usb/devices/*:1.0; do
  [ "$(cat "$d/bInterfaceClass")" = e0 ] && echo "${d##*/}"
done
echo 1-1.2:1.0 > /sys/bus/usb/drivers/btusb/bind    # the name it printed
uci revert blue5.main.hci
/etc/init.d/blue5 restart
```

If `uci get blue5.main.hci` still reads `1` after that, the borrowed setting was saved. The commit
saves every other `blue5` change that `uci changes blue5` lists:

```sh
uci set blue5.main.hci=0
uci commit blue5
/etc/init.d/blue5 restart
```

**Only ever write the name ending `:1.0` to `bind` or `unbind`.** Unbinding `:1.1` alone hangs the
Pager until it reboots.

## The LED and the motor

| LED | When |
|---|---|
| green | the link is up and every node is fine |
| yellow | a node needs attention, or there is no node |
| red | a node is at fault |
| red, slow blink | the link is down |

With no device, it is green while every one of the Pager's radios the capture uses is recording, and
yellow while one is not, as during the wait for a GPS fix, or while one says `6 GHz off`. It is
never red.

The Pager vibrates once when the link drops. At each capture's end and at exit it sends
`LED FINISH`, except on a stop signal: the payload hands the LED back itself, since the `LED`
command takes about 0.4 s of the second the firmware allows.

## Troubleshooting

A failure's line says what failed and, where there is one, what to do. The error behind it, in the
OS's or the Bluetooth stack's words, goes to the log (`--log-file`).

Connecting and a capture's `link down: ` fault give the link's reason. Most are the transport's
own lines, such as `the USB connection dropped; check the cable`. The Pager words these itself:

| Line | Meaning |
|---|---|
| `no wartui device on the USB-A port: check its cable goes to the board's DATA port` | No device is attached. |
| `the device did not answer; if it stays silent, power-cycle it` | A port opened and nothing on it answered as a device. |
| `the device's USB port was refused: unplug its cable and plug it back in` | The OS would not open the device's port. |
| `the Pager's USB ports could not be read: unplug the device and plug it back in` | The OS would not list its serial ports. |
| `the Pager's Bluetooth failed; if it stays, press B and start again` | The Pager's Bluetooth failed, on Connecting. In a capture it ends `stop the capture and start again`. |
| `the Pager's Bluetooth is off` · `the Pager's Bluetooth is not here` | The adapter is off, or absent. |
| `could not connect to the device` | The link did not open, or its reason names a desktop's remedy. |

Elsewhere:

| Line | Where |
|---|---|
| `the Pager's Bluetooth failed; try again` · `could not pair with 9D:6C; try again` | Pair device |
| `this link choice lasts only until you exit: it could not be saved` | Home's Link |
| `no device, and the Pager's own Wi-Fi scan is off: turn on Pager Wi-Fi in Settings` | Home, after a start with Link on None. It names `Pager Bluetooth`, or both, when a WiFi + BT start lacks them. Or put Link on USB or Bluetooth to use a device |
| `scan waits for a GPS fix` | a capture with no device, on the nodes screen and the capture menu |
| `could not start the simulator` · `could not read the captures` | Home |
| `deleted 5 of 7 captures: wartui-2026-12-05-14-30-07.db was not deleted` | Captures, after a delete |
| `settings applied, not saved` | either Settings, after A: the rows are applied, and `wartui.toml` could not be written |
| `the Pager's gps unreadable` · `failed` · `gps: failed` | the nodes header, the faults and the GPS screen's title · the GPS screen's status · the wait for a fix |
| `WiGLE could not be reached: check the Pager's connection` · `WiGLE sent an answer wartui could not read` | an upload |
| `still running: stop it first. If it was just cut off, try again in 10 seconds` | an upload of a capture that has not ended |
| `the capture could not be opened` · `the capture could not be read` · `the upload's file could not be written` · `the export's file could not be created` | an upload or an export |

- **No device found.** Check that the cable goes to the device's DATA port.
- **No device heard over Bluetooth.** Check it is powered and near, and that no phone or computer is
  connected to it: it advertises to one at a time.
- **Not paired, or the device dropped this Pager.** Power-cycle the device and pick Pair device
  within 2 minutes.
- **The Pager's own Bluetooth may be off.** Some step of giving it back failed. Reboot the Pager, or
  restore it by hand ([§ "Hak5's Bluetooth"](#hak5s-bluetooth)). The log with `.adapter` appended
  says which step.
- **The Pager's own GPS may be off.** `pineapd`'s GPS setting or its restart failed. Reboot the
  Pager, or turn it on by hand ([§ "Hak5's `pineapd`"](#hak5s-pineapd)).
- **The Pager's own Wi-Fi may stay on 6 GHz alone, even after a reboot.** Its bands were saved while
  narrowed, or could not be checked. Restore them by hand ([§ "Hak5's `pineapd`"](#hak5s-pineapd)).
- **The Pager did not get ready, or another wartui is changing its settings.** A USB capture, or one
  with no device, could not borrow `pineapd`, or another wartui's helper holds it. Try again once it
  has ended, or reboot the Pager.
- **The Pager's settings are still being given back.** As for its Bluetooth (below): the next
  capture waits for them. If its GPS stays off, reboot the Pager.
- **A USB GPS receiver is not read.** Check that it is on the USB-A port or a hub there. With a fix
  on the device, the USB receiver is left closed. The `--log-file` log says what the search found.
- **The Pager's own Bluetooth may stay off, even after a reboot.** Its setting was saved while wartui
  had the adapter, or could not be checked. Restore it by hand
  ([§ "Hak5's Bluetooth"](#hak5s-bluetooth)).
- **The Pager's Bluetooth is still being given back.** A step takes longer than it should, and goes on
  without the app. A pairing or a capture over Bluetooth waits for it. If Hak5's Bluetooth stays off,
  reboot the Pager.
- **The screen stays taken after the app.** A stop that overruns the firmware's second kills the
  payload before it gives the screen back. Run `UI_RELEASE` over SSH.
- **Stopping it from SSH.** Send `SIGINT` to the payload's process group, as the firmware does:
  `kill -INT -<pgid>`. Busybox's `kill` takes no `--`. Field 5 of `/proc/<pid>/stat` is the app's
  group: `kill -INT -$(cut -d' ' -f5 /proc/$(pidof wartui-pager)/stat)`.

[`docs/pager-findings.md`](../../docs/pager-findings.md) has what the bench measured.

## Seeing the screens

```sh
cargo run -p wartui-pager --example render -- OUT_DIR
```

It writes a PNG per screen, drawn from the test fixtures on pagerctl's fake backend.

## The font

JetBrains Mono Bold, under the SIL Open Font License 1.1 (`fonts/OFL.txt`), embedded as a
pagerctl atlas. The Pager's licenses page gives the license in full (Settings from Home →
Open-source licenses). `tools/pager/fonts.sh` downloads the pinned release, checks it and builds the
atlas, which is committed, so a build needs neither the script nor FreeType.
