# wartui-ffi

The library an Android or iOS app loads: the app core (`wartui-mobile`), which runs the captures,
uploads and firmware updates, and what the phone gives it, its Bluetooth radio, USB port, settings
stores, location, health and log, through [UniFFI](https://mozilla.github.io/uniffi-rs/)-generated
Kotlin and Swift. The core's own types cross unchanged, so a phone shows a capture by the same
rules as the terminal (`crates/wartui-app/src/view/mod.rs`).

## The object model

| The phone implements | The phone calls |
|---|---|
| `RadioDriver` | `Radio`: `heard`, `completed`, `notified`, `dropped` |
| `PickerDriver`, on iOS alone | `Radio.withPicker`, answered through `Radio.completed`, and `Radio.devicesChanged` |
| (nothing) | `WartuiApp`: `start`, `send`, `model`, `nextModel`, `nextTrail`, `territoryTile`, `shutdown` |
| | `UsbPorts`: `attach`, `detach`, the phone's USB port, which `WartuiApp` opens |
| `SettingsStore` | `Settings`: `open`, `unsaved` |
| `SecretStore` | |
| `LogSink` | `logTo` |
| | `LocationFeed`: `push`, `lost`, `wanted`, `nextWanted`, `state` |
| | `HealthFeed`: `set` |
| | `WifiFeed`: `push`, `report`, `scanning`, `nextScanning` |
| | `BluetoothFeed`: `push`, `report`, `scanning`, `nextScanning` |
| | `CellFeed`: `push`, `report`, `scanning`, `nextScanning` |

`linkUuids()` gives the link service's UUIDs, and `pairingUuid()` the one a device lists while its
pairing window is open. Both languages rename the app core's names that clash
with a platform's (`uniffi.toml`): its object `App` is `WartuiApp` (SwiftUI's `App`), and its
`Intent` `WartuiIntent` (Android's `Intent`, Apple's `AppIntent`).

### The app core

`WartuiApp` is the app core, `wartui-mobile`'s `App`: one object that holds the link, runs the
flow from no device to a capture's summary, and publishes a numbered `AppModel`, a model per tab.
The phone draws the latest model, follows `nextModel`, and sends a `WartuiIntent` for each tap.
`send` returns at once, and throws `Rejected.ShutDown` once `shutdown` has been called. The last
model is the shut-down one, with no device and `wants.keepAlive` false; `nextModel` hands it over,
then returns null. A dropped `WartuiApp` stops any capture in the background.

A capture runs over a device, or from the phone's own radios with nothing connected
([`docs/sources.md`](../../docs/sources.md) § "A capture with no device"). `link.kind` is null for
all of the second kind, through every stage from `WaitingForFix` to `Summary`, so read whether
there is a device from it and never from the stage. `ScanModel.startLock` says why each scan type's
Start is locked, and the two can differ. `ScanModel.noDevice` is the line that says only the
phone's radios scan, and `nodesLine` is null with no device: show no node count then.
`ScanModel.nodes` holds a mark per node, for a pip each, and `slots` the carrier's places: a slot
with no mark is an empty place. With no device `nodes` is empty and `slots` is 0.

The Map tab's trail is a stream of its own, too large to ride every model: `nextTrail(epoch,
afterSeq, rev)` takes what the phone holds from its last `TrailDelta` (0, 0 and 0 at first) and
returns the closed segments it lacks and the open one. Another `epoch` returns a reset and the
whole trail at once; the current one waits for a change. `MapModel.epoch` names the trail a model
describes. `nextTrail` returns null once the app has shut down.

| An app built on `WartuiApp` uses | It leaves to `WartuiApp` |
|---|---|
| `Radio` over its `RadioDriver`, and its `PickerDriver` where it has one; `UsbPorts`, where the phone can be a USB host; `Settings.open` over its two stores; `LocationFeed`; `HealthFeed`; `WifiFeed`; `BluetoothFeed`; `CellFeed`; `logTo`; `linkUuids`; `pairingUuid`; `maxFixAccuracyM`; `sourceReportEveryMs` | The link, the captures, their shares and uploads, the updates, and saving the settings, through `SettingsIntent` |

The binding carries nothing else beside the `testing` feature's seams (§ "Smoke tests").
`AppConfig.capturesDir` holds every capture, `tempDir` is where an upload's parts are built
and, under `shares/`, the CSVs built for a share, each kept at least a day, and `dataDir` holds what
the app keeps that is not a capture:
`territories.db`, the WDGWars territory cache, and under `firmware/` the release images UPDATE
downloads. On Android `dataDir` is the files directory, since the cache directory may be emptied
under an open connection. `form` (a phone or a tablet) and `platform` (Android or iOS) say what the
app runs on, and neither has a default: the model's lines name it, as "this phone",
"this iPhone" or "this iPad". On Android, `WartuiApp.start` throws `AppException.NoTempDir` until
the app sets `SQLITE_TMPDIR` (§ "Packaging").

The Map tab's WDGWars territories ride `MapModel.territory`: the overlay's `state`, a `line`
wording it when something is in the way, the oldest stored tile's `age` in view, the `told` last
failure, the `drawZoom`, `mergeZoom` and `tileMaxZoom` its tiles go by, the `tapZoom` from which a
tap selects a cell, the `selected` cell, and a `revision` that moves on each commit. The phone sends
`MapIntent.territories` with the overlay's preferences at start and on each change,
`MapIntent.camera` each time the camera rests, `MapIntent.tap` where the operator taps, and
`cancelTerritories` for the operator's CANCEL. The core asks WDGWars only while the map is
visible, the overlay on, a WDGWars key set and the camera at `drawZoom` or closer, once the camera
has rested a second, one request at a time. A failure, or CANCEL, holds these requests for a
minute.

SAVE FOR OFFLINE fetches the territories around the phone before a drive out of coverage. The
phone's save-for-offline box sends `MapIntent.keepOffline(radius)` from its REFRESH, with the
radius the operator chose from `keepRadii`, and `cancelKeepOffline` for its CANCEL. It sends
`MapIntent.keepShown(true)` while the box is on screen and `keepShown(false)` as it leaves, and
the core wants location meanwhile, since with no device `here` is the phone's fix. The core centers
the circle on the model's `here`. With none, it waits up to 2 minutes for one, wanting location
meanwhile, and `keepProgress` says why the phone gives none; if none comes, `keepTold` says so and
it asks nothing. It asks for every tile of the circle fetched more than five minutes ago, or never,
one request at a time, with the overlay on and a WDGWars key set, whatever the map shows. It shares
the view's one request at a time: a keep waits for a view's fetch, and the view's plan waits for
the keep. What landed stays after a cancel or a failure, and a failure is not retried. Turning the
overlay off cancels it.

| Field | Value |
|---|---|
| `keepRadii` | the three radii, each a `KeepChoice` worded in the units set: `50 mi` or `80 km` |
| `keepProgress` | while a keep waits or runs: `on` of `of` requests, worded `waiting for a position`, with why the phone gives none, `starting` or `2 of 5`; show CANCEL then |
| `keepTold` | how the last keep ended: refreshed, with the cells; canceled; failed, and why; no position within 2 minutes |
| `stored` | what the phone holds: its cells and the oldest tile's age, read at start and after each fetch |

Keeping the streets for offline use rides `MapModel.streets`, apart from the territories. The core
plans and the phone downloads, since only MapLibre's `OfflineManager` fills the map's tile
database. The phone sends `MapIntent.streets(on)` with its streets switch at start and on each
change, `keepStreets(radius)` with a radius from `radii`, `cancelKeepStreets` for its CANCEL, and
`streetsKeepShown(true)` while the streets' keep is on screen and `streetsKeepShown(false)` as it
leaves; the core wants location meanwhile. With no position the press waits up to 2 minutes for
one, as the territories' keep does. A press is refused while the streets are off or a keep waits
or runs.

While a keep runs, `order` says what to download: the box (`south`, `west`, `north`, `east`, never
across the antimeridian), `minZoom` to `topZoom`, the `tiles` planned, at most `maxBytes` and at
most `parallel` requests at once, as OpenFreeMap's terms allow one download. Report its progress
with `streetsProgress(id, tiles, bytes)` and its end with `streetsEnded(id, end)`: `kept`,
`capped` at `maxBytes`, or `failed` for the `network` or `storage`. A `capped` keep is worded from
the last progress reported, so report the tiles kept before the end. A report with any other `id` is
ignored. CANCEL and the streets turned off take the order out of the model: stop the download then,
and report nothing. The order's box and center are never logged.

The phone keeps up to five areas, a region each. Store the order's `lat`, `lon`, `meters` and
`keptUnix` with its region. Once a keep ends `kept` or `capped`, drop the region `replaces` names,
if any, and no other; a keep that fails or is canceled drops none. Send `streetsHeld` with every
region the phone holds, each a `StreetsHeld` with its region's `id` and what its order said, at
start, at each keep's end and after each removal; an empty list for none. The core places each
keep against that list, and offers REFRESH again as it hears a keep's end, so send the list with
the replaced region dropped before `streetsEnded`. A removal is the phone's own: drop the region an `areas` row names, after
the operator confirms, then send `streetsHeld` again.

| Field | Value |
|---|---|
| `radii` | the three radii, each a `StreetsChoice`: its `label`, and the `estimate` around the phone now, `to zoom 13, 2,475 tiles, up to 50 MB` |
| `progress` | while a keep waits or runs: `on` of `of` tiles, worded `waiting for a position`, with why the phone gives none, `starting` or `1,200 of 2,475 tiles, 18.3 MB`; show CANCEL then |
| `told` | how the last keep ended: kept, stopped at the cap, canceled, failed and why, or no position within 2 minutes |
| `total` | the areas held, together: `3 of 5 offline areas saved, 112.4 MB`; none for none |
| `areas` | each area held, newest first, a `StreetsArea`: its region's `id` and its `line`, `saved 3 days ago, 50 mi, 2,475 tiles to zoom 13, 31.2 MB, here` or `…, 120 mi away` |
| `next` | what a keep around the phone does: `saving here adds an area`, `saving here replaces the area saved 3 days ago`, or `5 areas saved; saving here replaces the oldest, saved 12 days ago`; none with no position or the streets off |
| `order` | the download to run, while a keep runs |

`WartuiApp.territoryTile(z, x, y)` gives what to draw, a web-mercator tile at a time, as a
[Mapbox Vector Tile](https://github.com/mapbox/vector-tile-spec/tree/master/2.1) of version 2. Give
the map a vector source that asks for its tiles here, with `drawZoom` as its least zoom and
`tileMaxZoom` as its greatest. Past the greatest, the map draws those tiles larger.

| Layer | Geometry | Property |
|---|---|---|
| `cells` | a polygon per held cell, or per run of adjacent cells of one gang in a row | `color`, the gang's, a string as `#rrggbb` |
| `grid` | the gray grid's lines over the stored 1° tiles, an edge two of them share drawn once | none |

| Tile zoom | Holds |
|---|---|
| below `drawZoom`, or past `tileMaxZoom` | nothing |
| from `drawZoom`, while `z + 1` is at most `mergeZoom` | runs, and no grid |
| up to `tileMaxZoom` | single cells, and the grid |

Where a tile of single cells has no grid, nothing is stored, which is not the same as unheld. Each
tile reaches a little past its edges, across the antimeridian too, so no stroke is cut at one.

It blocks on the read. Call it on the map's own worker threads, several at once, never on the main
thread.

| Answer | Means | Do |
|---|---|---|
| bytes | a tile to draw | give them to the map |
| empty bytes | nothing to draw there: the overlay off, a zoom or an address out of range, or nothing stored | give the map an empty tile |
| none | the read failed, and the log says why | read it once more, then answer the map with an error: MapLibre does not ask again for a failed tile while it stays in view |

A tile carries no revision. Have the map ask for its tiles again when the model's `revision` moves,
and when its `state` leaves `Off`: a tile asked for just after the overlay is turned on can come
back empty, before the model shows it on.

[`docs/territory-findings.md`](../../docs/territory-findings.md) § "The overlay on a phone" holds
the bench behind each boundary, `tapZoom` included. A tap selects the held cell under it, and the
model's `selected` carries its bounds, its gang's name and color, its AP `count` and the
`countLine` worded. A tap on the selected cell, an unheld cell or a tile not stored clears it.
Below `tapZoom` a tap selects nothing but still clears it, and with the overlay off a tap is
ignored. Each commit reads the selected cell again, and clears
it when no gang holds it; turning the overlay off, or the camera resting below `drawZoom`, clears
it.

The Device tab's `DeviceModel.update` carries UPDATE: what it offers and why it is locked, the
update running, and how the last one ended, which stays until `DeviceIntent.DismissUpdate`.
`DeviceIntent.Update` and `StopUpdate` start and stop it, and `Stage.Updating` holds while it runs.

### The phone's USB port

Make one `UsbPorts`, give it to `WartuiApp.start` as `usb`, and leave it there: `attach` offers the
device on the phone's port, `DeviceIntent.ConnectUsb` opens it, and `detach` takes it away. A link
over it runs the same flow as one over Bluetooth, and the model's `link.kind` says USB.
`ConnectUsb` with nothing attached changes nothing, and a notice says so.

`attach` takes the number of a descriptor that `UsbManager` opened for the device and that the app
has detached from its owner (a duplicate's `ParcelFileDescriptor.detachFd()`). **How it ends says
who closes the descriptor:**

| `attach` ends in | Who closes it |
|---|---|
| Success | The library, at `detach` or the next `attach`, once any link over it has ended |
| `Unsupported`, `NotUsb` or `NotFound` | The app: the library never took it |
| `Device` | Nobody: the library took it, and has closed it |

- **Let every `attach` finish.** It reads the device, which can take over a second. A canceled one
  may already own the descriptor.
- **Make the calls one at a time**, in the order the cable goes in and out.
- **After a replug, call `detach`, then `attach` with the new descriptor.** A capture over the link
  runs on, and the link finds the new port. A link that drops on its own leaves the port offered.

The object exists on every platform. Only Android can hand over a descriptor, so on iOS `attach`
always throws `Unsupported`.

## Settings

Each setting is a value of its own. `Settings.open` takes two stores the phone implements, and
cannot fail.

| Store | Key | Value |
|---|---|---|
| `SettingsStore` | `excluded-ssids` | `StoredValue.Texts` |
| | `device.remember`, `gps.wait-for-fix` | `StoredValue.Flag` |
| | `device.mac`, `device.serial`, `device.bluetooth-address`, `device.link` | `StoredValue.Text` |
| | `gps.rate-hz` | `StoredValue.Number` |
| `SecretStore`: the Keychain or the Keystore | `api-keys.wdgwars`, `api-keys.wigle-name`, `api-keys.wigle-token` | text |

- **`get` throws when it holds something it cannot give**, such as an array that holds something
  other than text, and returns null only when nothing is stored. A lost `excluded-ssids` reported as
  nothing stored would record the networks the operator excluded.
- **One `SettingsStore.save` is one batch**, atomic where the platform has a transaction. It throws
  only when nothing was changed. `UserDefaults` has no transaction, and its setters cannot fail. A
  null `value` removes its key. A save writes only what changed, the API keys first.
- **Both are called on any thread.** They may read the app's model from inside a call, and a `save`
  must not cause another save.
- **Never log a `StoredValue` or a `SettingChange`.** Its generated `toString()` prints the value. A
  failed save's `detail` goes to the log, so give it the step and the exception's class alone. A
  failed `get`'s does not: the library logs the setting's key and the kind of error.

A value that cannot be used costs that value alone: its default is in force, it is removed from the
store, and `SettingsModel.faults` has a line for it. An API key that cannot be read stays stored
until a new one is set.

An excluded list that cannot be read stays stored too, and locks what applies it: each scan type's
Start, uploads, CSV shares and changes to the list. `SettingsModel.excludedLock` says so while it
holds. `StartNewExcluded` then opens the `newExcluded` confirm, whose `line` is what the yes gives
up, so the app asks the question in its own title. `ConfirmNewExcluded` with its ticket saves an
empty list and ends the locks.

The app core saves through `SettingsIntent`: `Apply` puts the staged device rows in force and saves
them, and `Step` on a phone row, `SetKey`, `AddExcluded` and `RemoveExcluded` save at once.

## Uploads

`CapturesIntent.PrepareUpload` reads a capture, or every capture not yet uploaded, and builds each
site's upload with the API keys the settings hold and without the networks they exclude, and
contacts nothing. The Captures tab's job then shows `UploadConfirm`, each site's rows and the
`ticket` the yes takes, or `UploadRefused` and why. A capture of test data, simulated or placed by a
typed-in position, is refused for every site.

A capture is uploaded after it ends. The running one's card has `can.upload` locked, `PrepareUpload`
of it is refused with a notice, and `AllNew` leaves it out.

- **`ConfirmUpload` with its ticket is the operator's yes.** An upload publishes to the operator's
  profile and cannot be taken back, so send it only from the operator's confirmation of what
  `UploadConfirm` showed. A ticket the confirm on show does not carry sends nothing.
- **A lost answer reads as a failed send.** The site may have taken the file all the same, so a
  retry may send the rows again.
- **A site is recorded once it has queued the whole capture.** One recorded is not sent it again,
  and one that failed partway is sent it whole.

## Firmware updates

`DeviceIntent.Update` runs UPDATE over the link the app holds, USB or Bluetooth, and
`DeviceModel.update` shows it (§ "The app core").

- **The device goes first, then the nodes.** A node update needs a device that reads its
  messages, so a failed device step runs no nodes step. The confirm warns that a device whose
  update fails is recovered from a computer. STOP aborts the device's image while it is sent; from
  `Installing` until the nodes step starts, `UpdateRunning.stopLock` says why STOP is refused.
  `UpdateRunning.noticeLine` is the line a notification shows under the step. The nodes reboot into
  the new firmware together, and the device then has each recalibrate its receiver, one at a time,
  which the update does not wait for.
- **The link is held to one device.** A Bluetooth link opened with no device named or remembered
  goes to the only one advertising, and after the device's reboot it could reach another. So UPDATE
  closes it and opens it again, named by the address the device announced, before it sends anything,
  and the phone may not pair on it.
- **Keep the app alive while it runs.** `wants.keepAlive` holds through `Stage.Updating`: a device
  update can run several minutes and reads its outcome across reconnects. Run the foreground
  service it asks for, so the OS does not suspend the app.
- **A device on another major, or another build of this one, takes an update and nothing else.**
  The two share only the frozen core of the link, which names, updates and restarts the device. The
  connect's `Problem` offers `Remedy.UpdateBridge`, and UPDATE opens its own link to that device;
  when the app is the older end, it offers `Remedy.UpdateApp`. A device a minor apart is captured
  over.

## What a phone's adapter keeps to

- **A request returns at once and is answered once.** A `RadioDriver` method that takes a
  `request` id starts the work and returns; its result goes to `Radio.completed` with that id,
  later, from any thread. Throwing fails that request. `src/radio.rs` has the rest of the
  contract, which is `wartui_bridge::pipe`'s (`crates/wartui-bridge/src/pipe.rs`).
- **Report for the current link only.** `Radio.notified` and `Radio.dropped` name a peer, not a
  link, so ignore the callbacks of a link closed or replaced: on Android an old `BluetoothGatt`'s,
  on iOS those for a peripheral since reconnected. Report a link's drop before answering a later
  `connect` to the same peer.
- **Calls arrive on any thread.** Every method the phone implements may be called from any of the
  library's threads; on Kotlin, JNA may use a new one for each call. Keep the methods short and
  thread-safe, and hand work to the stack's own queue.
- **Refuse a `connect` that may not pair to a peer the OS holds no bond for.** With `mayPair`
  false, answer `Completion.Failed` with `RadioErrorKind.NoBond` before connecting, so the
  library's own reconnects never show a pairing request.
- **Name a pairing that failed.** When the OS began pairing on a link to a peer it held no bond
  for, and the link ends or a request fails with no bond made, answer `Completion.Failed`, or
  `Radio.dropped`, with `RadioErrorKind.PairingFailed`. The library says the device may have
  refused the phone, since range lost mid-pairing ends the same way. A link's end the OS names as
  a timeout stays `RadioErrorKind.Disconnected`. The OS may never say that it began pairing:
  Android pairs as the phone subscribes, so the end of such a link while its subscription waits
  for an answer is a failed pairing there, whatever Android says of the bond.
- **Name a pairing request the operator declined.** Android then leaves the link up and never
  answers the subscription. So when the bond falls from bonding to none while a subscription
  waits, and the link stays up, answer `Completion.Failed` with
  `RadioErrorKind.PairingNotAccepted`. The library says so and ends the link, rather than raise
  the request again. Android says that the bond fell and that the link ended apart, in no promised
  order, so wait 500 ms for an end first: a link that ends within it is `PairingFailed`. A request
  nobody answers needs nothing more: the device ends the link, and the library tells that
  `PairingFailed` from a refusal by how long the subscription waited.
- **Where the OS pairs in a picker of its own, hand it over.** iOS sets a device up and pairs it
  in its accessory picker, and an app's scan hears only the devices set up there. Implement
  `PickerDriver` and make the radio with `Radio.withPicker`. The core then shows the picker for
  FIND DEVICES, and connects the device picked. The app draws `ConnectModel.findHint` beside FIND
  DEVICES at all times. Such an adapter keeps to these too:
  - `pick` answers `Completion.Picked`, once, with the device and its `id`. It answers with no
    device when the picker was canceled, when nothing was found, and when the operator declined a
    removal.
  - `pick` with `again` first removes the phone's entry for that device, if there is one, since the
    picker leaves out a device that has one. It waits for the app to be active again, then shows
    the picker.
  - `pairsOnConnect` answers false, since no connect pairs. With true, a slow subscription tells
    the operator to accept a pairing request that never shows.
  - `recall` of a key that is not set up answers `Completion.Failed` with `RadioErrorKind.NoBond`,
    as when the operator forgot the device in Settings. `known = false` would lead to a scan that
    cannot hear it, and the app would say the device is not answering.
  - `connect` to a device not set up answers `RadioErrorKind.NoBond` before connecting, whatever
    `mayPair` is.
  - `known` lists the devices set up, each with its `id`. The OS lists no service data, so the
    adapter keeps each `id` itself. The core asks before any scan too: at a start that connects
    nothing, each time a connect or a link ends, and after `Radio.devicesChanged`. Hold the request
    while the OS has no list yet: the core waits 5 s.
  - Call `Radio.devicesChanged` when the OS adds or removes a device set up with the app outside a
    pick, as when the operator forgets one in Settings. Update what `known` lists first. The core
    then asks for the list again, unless a device is connected, being connected or searched for.
    A call during a pick does no harm, since the core lists the devices again when the pick ends.
  - A lost bond the OS does not name may show as a link that drops right after it connects, before
    `discover` answers. Report `RadioErrorKind.PeerForgotBond` only when that repeats, since range
    ends a link too.
- **On Android, ask for a larger MTU before completing `connect`.** Android starts a link at 23;
  the device serves 247, and the transport cuts its writes to the MTU it reads from `mtu`.
- **A fix is stamped on this device's clock.** `LocationFix.atMs` is when it was taken, in Unix
  milliseconds; where the platform stamps satellite time, give the wall clock less the fix's age.
  Mock fixes, and fixes without an accuracy or worse than `maxFixAccuracyM()`, are refused
  (`crates/wartui-core/src/feed.rs`).
- **A Wi-Fi result is stamped on this device's clock too.** `WifiResult.heardAtMs` is the wall
  clock less the result's age on the monotonic clock. Map the platform's security onto
  `WifiSecurity`, the node's ladder, with a mode it lacks as `Undefined`. A BSSID that is no address
  or a frequency in no band is counted `invalid`. `WartuiApp.start`'s `wifi` runs it with each
  capture started after `SettingsIntent.SetPhoneWifi(true)`: scan while `scanning` is true, and
  report the scanner's `SourceReport` at each change and at least every `sourceReportEveryMs()`.
- **A Bluetooth result is stamped the same way**, in `BluetoothResult.heardAtMs`. An address that
  is no address, or an `rssi` of 127, which is no reading, is counted `invalid`.
  `WartuiApp.start`'s `bluetooth` runs it with each capture started with Bluetooth after
  `SettingsIntent.SetPhoneBluetooth(true)`, scanned and reported by the same rules. The nodes scan
  no Bluetooth in such a capture, whatever the scanner reports, so its state is all that tells the
  operator of a problem: report `Running` only once a scan has heard something, and `Waiting` until
  then. Skip the operator's own bonded devices ([`docs/sources.md`](../../docs/sources.md) § "The phone's Bluetooth").
- **A cell result is stamped the same way**, in `CellResult.heardAtMs`, and each field is what the
  platform gave, an unknown one included. The core counts `invalid` a cell with no full identity, as
  most neighbors are, and one whose `dbm` is null or outside -200 to 0, so expect some in every
  tally and log none. `WartuiApp.start`'s `cell` runs it with each capture, of either scan type,
  started after `SettingsIntent.SetPhoneCell(true)`, scanned and reported by the same rules. Report
  `RadioOff` when airplane mode is on or location is off. `ScanModel.cells` and
  `SummaryModel.cells` are null in a capture without it, and zeros included in one with it. Never
  log a `CellResult`: its generated text prints the cell's identity
  ([`docs/sources.md`](../../docs/sources.md) § "The phone's cell towers").
- **Refuse a scan the OS would give no results.** Android starts a Bluetooth scan without precise
  location, or with location off, and reports nothing heard. So check before `startScan`, and
  answer `Completion.Failed` with `RadioErrorKind.LocationRefused` or `LocationOff`: the app then
  offers `Remedy.GrantLocation` or `Remedy.TurnLocationOn`. Answer `known` and `connect` as ever,
  since neither needs location. FIND DEVICES then fills `ConnectModel.nearby` with the devices the
  OS knows and sets the location `problem` beside them, so show both: nothing heard those devices.
  The core connects to one only when the operator picks it, and still connects to the remembered
  one. While that fails for a reason with a remedy of its own, such as a pairing the device
  dropped, `problem` is that one rather than the location's. A scan refused so takes nothing from
  the budget of scan starts.
- **On Android, `altMsl` is `Location.getMslAltitudeMeters()`, API 34 and later.** Below it,
  leave `altMsl` out: `getAltitude()` is a height above the ellipsoid, not above sea level.
- **With the phone's location in the chain, the device's receiver is a bonus.**
  `DeviceModel.receiver` carries it only while it talks, so a device without one is never a "no
  receiver". `ScanModel.locationRemedy` says what the phone can offer when its location is lost,
  and `MapModel.here` carries the coordinates for a "you are here".
- **Errors are typed.** Every error and state is an enum for the app to word; a `detail` string
  is the failure's own account from below, for a log.

`src/lib.rs` has the threading rules, and each module's `//!` the rules it keeps.

On Android, `GattDriver` keeps to these (the repository's
`android/app/src/main/kotlin/racing/deadbear/wartui/gatt/GattDriver.kt`). It implements this
binding's `RadioDriver` and reports to `Radio` through `RadioInterface`, and `WartuiApplication`
passes that `Radio` to `WartuiApp.start`. `GattDriverTest` beside it holds each point above as a
test against a scripted `BluetoothGatt`. The fix's points are `AndroidLocationSource`'s and
`LocationPump`'s (`platform/location/` beside it): the fix's time from its age, sea-level
altitude from API 34 only, and the platform's mock flag passed on.

Android names a peer that forgot the phone in neither the link's status nor the request's. It
says so in a broadcast beside them, which is why the driver waits half a second on a bonded
peer's dropped link before it reports `PeerForgotBond` or a plain drop
([`docs/android-terminal-findings.md`](../../docs/android-terminal-findings.md) § "A bridge that
forgot the phone").

## Generating the bindings

Build the library and `uniffi-bindgen` (`crates/wartui-bindgen`, on the same `uniffi`), then run
the generator on the library in library mode:

```sh
cargo build -p wartui-ffi -p wartui-bindgen
target/debug/uniffi-bindgen generate --library target/debug/libwartui_ffi.dylib \
  --language kotlin --out-dir out/kotlin       # or --language swift; .so on Linux
```

Kotlin lands in package `racing.deadbear.wartui.core` and needs JNA and kotlinx-coroutines; Swift
is module `WartuiCore` over the C module `WartuiCoreFFI` (`uniffi.toml`).

## Packaging

```sh
crates/wartui-ffi/package/build.sh [android|ios|all]    # default all
crates/wartui-ffi/package/build.sh android --abi arm64-v8a|x86_64
crates/wartui-ffi/package/build.sh ios --simulator
```

The last two build one library, in less time, for an app run in one place. `--abi` makes no AAR.
An XCFramework made with `--simulator` builds no app for a device.

| It makes | Where, under the repository |
|---|---|
| `libwartui_ffi.so` for `arm64-v8a` and `x86_64` | `android/wartui-core/generated/jniLibs/` |
| The Kotlin binding, with `android = true` | `android/wartui-core/generated/kotlin/` |
| The release AAR | `target/phone/android/wartui-core.aar` |
| `libwartui_ffi.a` for the device and the arm64 simulator | `target/<triple>/release/` |
| `WartuiCoreFFI.xcframework`: both libraries, the C header and module map | `crates/wartui-ffi/swift/` |
| `WartuiCore.swift` | `crates/wartui-ffi/swift/Sources/WartuiCore/` |
| The Rust crates' license notices, `rust-crates.txt` | `target/phone/licenses/`, and in each platform's place below |

All are release builds, and git ignores them. Neither ships the `testing` feature, and the script
fails a binding that exports it. Android needs an SDK (`ANDROID_HOME`, else
`~/Library/Android/sdk` on macOS and `~/Android/Sdk` on Linux) and an NDK (`ANDROID_NDK_HOME`,
else `ANDROID_NDK_LATEST_HOME`, else the newest in the SDK); iOS needs Xcode.

| Minimum | |
|---|---|
| Android | API 33 (`minSdk`, and the NDK clang the library links with) |
| iOS | 27.0 (the package's platform, and `IPHONEOS_DEPLOYMENT_TARGET`) |
| Swift | 6.4, in the Swift 6 language mode |

**An Android app** depends on the AAR. A file carries no dependency list, so the app also names
JNA and kotlinx-coroutines, which the binding calls through:

```kotlin
dependencies {
    implementation(files("libs/wartui-core.aar"))
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")
}
```

The AAR carries the R8 rules JNA and the binding need, and asks for no permission: the app
declares Bluetooth and location. Google Play requires native libraries aligned to 16 KB pages:
the script links with `-z max-page-size=16384` and fails a library with a `LOAD` segment
aligned to less. JNA 5.19.1's `libjnidispatch.so` is aligned too.

The repository's `android/` is the Gradle project that builds the AAR (`:wartui-core`) and the
phone app (`:app`), with its wrapper and dependency verification
(`gradle/verification-metadata.xml`); `gradle/libs.versions.toml` pins every version it builds
with. `:app` depends on `:wartui-core` as a project (`implementation(project(":wartui-core"))`),
so it builds from the same `generated/` and never from the AAR file. Its
`./gradlew :wartui-core:connectedAndroidTest` runs the shipped binding on ART
in a running emulator; the test is JUnit 5, which the `de.mannodermaus.android-junit` plugin runs
on a device. CI runs it beside the app's own emulator tests (`.github/workflows/android-app.yml`).
`./gradlew ktlintCheck` checks the format of the hand-written Kotlin, the smoke
test's included, against ktlint's defaults, and `./gradlew ktlintFormat` fixes it. CI runs the
check when the Kotlin or the Gradle project changes.

**An iOS app** adds `swift/` as a local package (Xcode's "Add Package Dependencies", "Add
Local", or `.package(path: "…/crates/wartui-ffi/swift")`) and imports `WartuiCore`. Its test runs
on a simulator: `xcodebuild test -scheme WartuiCore -destination 'platform=iOS Simulator,…'`. CI
builds that test with the iOS app's, on a PR or on `main`, and runs it on `main`
(`.github/workflows/ios-app.yml`); a branch asks for a run with
`gh workflow run ios-app.yml --ref <branch>`.

**SQLite's temporary storage.** A share's CSV and an upload sort through temporary files. An Android
app names their directory once, before `WartuiApp.start`:

```kotlin
Os.setenv("SQLITE_TMPDIR", context.cacheDir.absolutePath, true)
```

Without it, `WartuiApp.start` throws `AppException.NoTempDir`, before any work. The script fails a library whose SQLite is not built to keep temporary storage in
files. On iOS SQLite uses the app's `TMPDIR` (`src/temp.rs`, `crates/wartui-core/src/export.rs`).

**License notices.** An app shows the licenses of the crates the library links.
`package/licenses.sh OUT_FILE` writes them as plain text, and `build.sh` runs it first for either
platform:

| Platform | The notices |
|---|---|
| Android | The AAR's asset `licenses/rust-crates.txt`, from `android/wartui-core/generated/assets/` |
| iOS | The package's resource `rust-crates.txt`, read with `RustLicenses.text()` |

It fetches the locked crates, then runs
[cargo-about](https://embarkstudios.github.io/cargo-about/) 0.9.3 frozen, so the notices come from
each crate's packaged license files and no other host:

```sh
cargo install --locked --features cli cargo-about@0.9.3
```

`licenses.sh` refuses any other release. CI installs the same one in five places, which change
with it: the `licenses` and `mips` jobs in `.github/workflows/wartui.yml`,
`.github/actions/ios-binding`, `.github/actions/android-binding`, which every Android build
in CI goes through, the release's APK included, and the `pager` job in
`.github/workflows/release.yml`. The `licenses` job runs on
every push and PR, so a dependency change fails it before the merge.

`licenses.sh --pager OUT_FILE` writes the notices of the crates `wartui-pager` links, for its
32-bit MIPS target, under the same `about.toml`, laid out by `package/about-pager.hbs`.
`tools/pager/package.sh` ships them in the Pager's payload.

`package/about.toml` lists the phones' targets, the accepted licenses in order of preference
(of `MIT OR Apache-2.0`, the one listed first ships), and clarifications for crates whose
license files harvesting misreads. The workspace's own crates set `publish = false`, which leaves
them out: a workspace crate the library comes to link sets it too. `package/about.hbs` lays out the
file. The script fails on:

- **A license not in `accepted`.** Read the license, then add it if the app can ship it; never
  to make the build pass.
- **A clarification that no longer matches**, as when a crate's new release changes its license
  file. Read the new file, then update the clarification's `start`, `end` and `checksum`
  (`cargo about clarify` computes one).

## Smoke tests

```sh
crates/wartui-ffi/smoke/run.sh [kotlin|all] [GRADLE_OPTION...]    # default all; prints OK <language>
crates/wartui-ffi/smoke/run.sh swift
```

It builds the library with the `testing` feature, which adds `WireSim`, a simulated device at the
byte level; `ReleaseServer`, a release of this build's node image served from `127.0.0.1`; and
`WartuiApp.startWithEndpoints` and `startWithFleetBehind`, whose uploads and release fetches go to
local listeners. It generates both bindings under `target/ffi-smoke/`, and runs a program in each
language:

1. **`app`.** A `WartuiApp` from `startWithFleetBehind`, whose simulated nodes run a minor version
   behind this build. Its territory overlay, with no WDGWars key, asks for one. A typed-in API key
   is kept in an in-memory `SecretStore`, not the `SettingsStore`. UPDATE brings the three nodes up
   to date from a `ReleaseServer`, since a node behind is never assigned. Then it scans Wi-Fi and
   Bluetooth placed by a pushed fix, stops, shares the capture as a CSV, and has its upload refused
   as test data, which contacts nothing.
2. **`loopback`.** A `WartuiApp` over a loopback `RadioDriver` to a `WireSim`, connected with no
   device named, which remembers the device through an in-memory `SettingsStore`.
3. **`unreadableList`, in Kotlin.** A `WartuiApp` over settings whose excluded list cannot be read
   locks both Starts, until a new list is started. The iOS app's own tests cover this in Swift.
4. The log sink heard the library.

It needs a JDK's `java`, or `swiftc`, on `PATH`. The Kotlin program is a Gradle build of its own,
`smoke/kotlin`, which `run.sh` runs with `android/`'s wrapper. It takes its versions, the Kotlin
compiler's included, from `android/gradle/libs.versions.toml`, and checks what it fetches against
`android/gradle/verification-metadata.xml`. It needs no Android SDK. Options after `kotlin` or
`all` go to Gradle, and the script fails when one keeps the program from running. CI runs it on
macOS when the binding changes (`.github/workflows/bindings.yml`).

Swift written against the binding needs Swift 6.4 or later, and the smoke program compiles in the
Swift 6 language mode. The generated file itself keeps UniFFI's checks for older compilers.

The Rust tests (`cargo test -p wartui-ffi`) drive the same paths through the crate's API.
