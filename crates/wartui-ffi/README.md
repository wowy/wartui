# wartui-ffi

The library an Android or iOS app loads: the app core (`wartui-mobile`), and `wartui-app`'s
captures, settings, Bluetooth and USB links, uploads and firmware updates, through
[UniFFI](https://mozilla.github.io/uniffi-rs/)-generated Kotlin and Swift. The app's own types
cross unchanged, so a phone shows a capture by the same rules as the terminal
(`crates/wartui-app/src/view/mod.rs`).

## The object model

| The phone implements | The phone calls |
|---|---|
| `RadioDriver` | `Radio`: `heard`, `completed`, `notified`, `dropped` |
| | `bridgesNearby`: every device the radio hears or the OS lists, for a picker |
| (nothing) | `WartuiApp`: `start`, `send`, `model`, `nextModel`, `nextTrail`, `shutdown` |
| | `UsbPorts`: `attach`, `detach`, the phone's USB port, which `WartuiApp` opens |
| `SettingsStore` | `Settings`: `open`, `unsaved`, `place`, `saved`, `save` |
| `SecretStore` | `settingsLimits`, `checkExcludedSsid` |
| `LogSink` | `logTo` |
| `ReadyListener` | `Link`: `simulated`, `bluetooth`, `isSimulated`, `ready`, `close` |
| | `LocationFeed`: `push`, `lost`, `wanted`, `nextWanted`, `state` |
| | `HealthFeed`: `set` |
| | `Session`: `start`, `view`, `nextView`, `showSky`, `stop` |
| | `Session`'s steering: `apply`, `applyExcluded`, `startWithoutFix`, `powerCycle`, `formatSd` |
| | `exportWigleCsv` |
| `UploadListener` | `prepareUpload`, then `PreparedUpload`: `shown`, `send` |
| | `NodeImage`, `BridgeImage`: `parse`; `fetchNodeImage`, `fetchBridgeImage` |
| `NodeUpdateListener` | `Link`'s node update: `hearNodes`, then `updateNodes` |
| | `NodesHeard`: `targets`, `boards`, `plan`; `NodePlan`: `rows`, `chosen` |
| `BridgeUpdateListener` | `Link`'s device update: `updateBridge` |
| | `Stopper`: `stop`, for either update |

`linkUuids()` gives the link service's UUIDs. Kotlin calls `Link.close` `disconnect`, since every
Kotlin object's `close()` frees its handle. Both languages call the rule enum `Invalid`
`BrokenRule`, since inside `SettingsException.Invalid` Kotlin would read `Invalid` as that variant,
and for the same reason the upload's `Missing` `MissingCredentials` and its `Unfollowed`
`JobUnfollowed` (`uniffi.toml`). Both also rename the app core's names that clash with a
platform's: its object `App` is `WartuiApp` (SwiftUI's `App`), and its `Intent` `WartuiIntent`
(Android's `Intent`, Apple's `AppIntent`).

### The app core

`WartuiApp` is the app core, `wartui-mobile`'s `App`: one object that holds the link, runs the
flow from no device to a capture's summary, and publishes a numbered `AppModel`, a model per tab.
The phone draws the latest model, follows `nextModel`, and sends a `WartuiIntent` for each tap.
`send` returns at once, and throws `Rejected.ShutDown` once `shutdown` has been called. The last
model is the shut-down one, with no device and `wants.keepAlive` false; `nextModel` hands it over,
then returns null. A dropped `WartuiApp` stops any capture in the background.

The Map tab's trail is a stream of its own, too large to ride every model: `nextTrail(epoch,
afterSeq, rev)` takes what the phone holds from its last `TrailDelta` (0, 0 and 0 at first) and
returns the closed segments it lacks and the open one. Another `epoch` returns a reset and the
whole trail at once; the current one waits for a change. `MapModel.epoch` names the trail a model
describes. `nextTrail` returns null once the app has shut down.

| An app built on `WartuiApp` uses | It leaves to `WartuiApp` |
|---|---|
| `Radio` over its `RadioDriver`; `UsbPorts`, where the phone can be a USB host; `Settings.open` over its two stores; `LocationFeed`; `HealthFeed`; `logTo`; `linkUuids`; `maxFixAccuracyM` | `Link`, `bridgesNearby`, `Session`, `exportWigleCsv`, `prepareUpload`, `Settings.save`, and `Settings.saved`, which returns the keys' text |

The binding keeps them all: the firmware updates take a `Link`, and the smoke and integration
tests use the rest. `AppConfig.capturesDir` holds every capture, `tempDir` is where an
upload's parts are built, and `dataDir` holds what the app keeps that is not a capture:
`territories.db`, the WDGWars territory cache, and under `firmware/` the release images UPDATE
downloads. On Android `dataDir` is the files directory, since the cache directory may be emptied
under an open connection. On Android, `WartuiApp.start` throws `AppException.NoTempDir` until the
app sets `SQLITE_TMPDIR` (§ "Packaging").

The Map tab's WDGWars territories ride `MapModel.territory`: the overlay's `state`, a `line`
wording it when something is in the way, the oldest stored tile's `age` in view, the `told` last
failure, the `drawZoom` and `mergeZoom` bands, the `tapZoom` from which a tap selects a cell, the
`selected` cell, and a `revision` that moves on each commit. The phone sends
`MapIntent.territories` with the overlay's preferences at start and on each change,
`MapIntent.camera` each time the camera rests, `MapIntent.tap` where the operator taps, and
`refreshTerritories` and `cancelTerritories` for the operator's REFRESH and CANCEL. The core asks
WDGWars only while the map is visible, the overlay on, a WDGWars key set and the camera at
`drawZoom` or closer, once the camera has rested a second, one request at a time. A failure, or
CANCEL, holds automatic requests for a minute; REFRESH tries at once.

KEEP FOR OFFLINE fetches the territories around the phone before a drive out of coverage. The
phone sends `MapIntent.keepOffline(radius)` with one of `keepRadii`, and `cancelKeepOffline` for
its CANCEL. The core centers the circle on the model's `here`; with none it says so in `keepTold`
and asks nothing. It asks for every tile of the circle fetched more than five minutes ago, or
never, one request at a time, with the overlay on and a WDGWars key set, whatever the map shows.
It shares the view's one request at a time: a keep waits for a view's fetch, and the view's plan
waits for the keep. What landed stays after a cancel or a failure, and a failure is not retried.
Turning the overlay off cancels it.

| Field | Value |
|---|---|
| `keepRadii` | the three radii, each a `KeepChoice` worded in the units set: `50 mi` or `80 km` |
| `keepProgress` | while a keep waits or runs: `on` of `of` requests, worded `starting` or `2 of 5`; show CANCEL then |
| `keepTold` | how the last keep ended: kept, with the cells; canceled; failed, and why; no position |
| `stored` | what the phone holds: its cells and the oldest tile's age, read at start and after each fetch |

`WartuiApp.territoryCells(bounds, zoom)` reads what to draw: the held cells in view as row runs,
the grid `step`, the zoom's `band`, the stored `tiles` and the `revision` it read at. Draw the
gray grid only over the stored tiles: a part of the view with none has no data, which is not the
same as unheld. The revision may be older than the data, never newer, so read again when the
model's revision moves past it, or when its territory state leaves `Off`. While the model shows
the overlay off it answers `Off`: a read sent just after the overlay is turned on can arrive
before the model shows it on. Past the cell cap it answers `TooMany`, and the phone draws nothing.
Below `drawZoom` it answers an empty view.

| Band | Zoom | Cells |
|---|---|---|
| `Hidden` | below `drawZoom` | none asked, read or drawn |
| `Merged` | `drawZoom` to below `mergeZoom` | adjacent cells of one gang in a row are one run |
| `Cells` | `mergeZoom` or closer | every run is one cell |

The two are equal now, so nothing is merged. A tap selects the held cell under it, and the model's
`selected` carries its bounds, its gang's name and color, its AP `count` and the `countLine`
worded. A tap on the selected cell, an unheld cell or a tile not stored clears it. A tap with the
overlay off or below `tapZoom` is ignored. Each commit reads the selected cell again, and clears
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

### A capture without `WartuiApp`

A capture: open `Settings` over the app's stores, make a `Radio` over the app's driver, pick a
device from `bridgesNearby`, open `Link.bluetooth` to it, wait for `link.ready` to show it,
`Session.start` over it (a `suspend` function in Kotlin, `async` in Swift) in the scan mode
`CaptureConfig.bluetooth` gives (absent keeps what the device does, or Wi-Fi from stopped), follow
`nextView`, and `stop`. The link stays open for the next capture, read meanwhile so the device's
stream never backs up into it, with the device it announced. `exportWigleCsv` writes the capture out
afterwards as gzipped WiGLE CSV files, leaving out the networks the settings exclude, as
`wartui export` does: `.gz` is added to the path, a split past 20 MB of CSV numbers the files
(`-1.csv.gz`, `-2.csv.gz`), and `Exported.files` names them. A file at the single name or the first
split name is refused with `Exists`, even when the export would not split, and a name that is the
capture itself with `IsCapture`.
The library reads the free space where the capture goes, so the app supplies nothing. With under
256 MB free `Session.start` is refused with `StartError.NoSpace` and creates no file; a capture that
falls under it ends itself, its views end, and `stop` gives the link back with `CaptureEnd.reason`.
`smoke/kotlin/Smoke.kt` and `smoke/swift/main.swift` do exactly that. Under `Link.simulated` the
view's `link.host` shows the simulator as a device on USB, as the terminal does: it describes no
real link.

`powerCycle` and `formatSd` are answered by the device in the view's `answers`, each answer
numbered so a new one is told from the last.

## Settings

The settings text is the TOML a desktop keeps in `wartui.toml`, in the app's `SettingsStore`.
Given a `SecretStore` too, `Settings.open` keeps the `[api-keys]` table there, in the Keychain or
the Keystore, and the rest in the settings store. A save writes both, the keys first.

A settings screen builds a `SettingsEdit`: the rows the device holds only when moved, and the
host's rows as shown. In a capture it seeds its rows from the view's `settings`, `Session.apply`
sends the moved rows and saves the host's, and `Session.applyExcluded` sends and saves the
excluded list alone.
With none running, `Settings.save` saves the host's rows and ignores the device's. Turning
remember on there remembers the device an idle `Link.bluetooth` opened with those settings has
announced, in the same save. `settingsLimits` gives the ranges an edit must keep to, and a value
outside them, or an excluded list `checkExcludedSsid` refuses, is a `SteerError` with nothing sent
or saved. What a save came to is a `Saved`, its rule typed when the settings break one.

## Uploads

`prepareUpload` reads a capture and builds each site's upload, with the API keys the settings
hold and without the networks they exclude, and contacts nothing. A site ready to send is a
`PreparedUpload`, whose `shown` is what a confirm screen shows: the sightings and the rows they
make, and the `parts` it goes in. WDGWars' sightings fold into a row per network per hour. WiGLE is
sent a row for each sighting with a position, so its `summary.rows` is the count to show. A capture
of test data, simulated or placed by a typed-in position, is refused for every site.

- **The upload is files in the temporary directory.** Each site's gzipped CSV is built in a
  directory of its own, made private, in the directory SQLite's temporary files go in (below), and
  each file is deleted once sent, then the directory. Dropping a `PreparedUpload` unsent deletes
  them. An app killed mid-upload leaves that `.upload` directory behind; no upload reads it. Past
  20 MB of CSV a site's upload is split into `parts` files, sent in turn: `UploadProgress.Part`
  comes before each. The first that fails ends that site's upload. `UploadOutcome.attempted` gives
  how each part attempted ended, in order, so a screen can name every job and transaction, and
  `sent` says how many of `parts` went.

- **`send` is the operator's yes.** An upload publishes to the operator's profile and cannot be
  taken back, so call it only from the operator's confirmation of what `shown` showed. It sends
  once; a second call is refused.
- **Run it in a background task.** It can take minutes: the uplink, then WDGWars' job followed to
  its end.
- **A lost answer reads as a failed send.** The site may have taken the file all the same, so a
  retry may send the rows again. `UploadOutcome.failed` says when a retry is called for.

## Firmware updates

`hearNodes` listens for the fleet's heartbeats, and its `plan`, made from checked `NodeImage`s,
is what a confirm screen shows and what `updateNodes` runs. `updateBridge` sends a checked
`BridgeImage` and reads the outcome across the device's reboot from the device's announcements,
which name the image it runs and whether it is still on trial. `fetchNodeImage` and
`fetchBridgeImage` take a release's images, checked against its `SHA256SUMS`, for the release tag
the app is built against.

`updateNodes` ends with the device restarting every node in turn, once two or more have rebooted into
the image, and tells the listener how that went. A `RestartFailed` or a `RestartSkipped` is a warning
and changes no node's outcome: the nodes may miss networks until the device is switched off and on.

- **Name the device, or remember it.** `Link.bluetooth` pins the link to the device named, else
  to the one the settings remember when it opens, and its transport refuses every other, so the
  app moves to another device by naming it. With neither it takes the only device heard, whose
  fleet would take the image, and an update over it is refused with `NotPinned`.
- **`App`'s UPDATE runs the device's step, then the nodes'**, over the link it holds, USB or
  Bluetooth: the device first, since a node update needs a device that reads its messages, and a
  failed device step runs no nodes step. An incompatible device's problem offers it too, and the
  update opens its own link to that device. Its confirm warns that a device whose update fails is
  recovered from a computer. STOP aborts the device's image while it is sent; from `Installing`
  until the nodes step starts, `UpdateRunning.stopLock` says why STOP is refused.
  `UpdateRunning.noticeLine` is the line a notification shows under the step: the device's line,
  or how many of the chosen nodes are done.
- **Run either in a background task the OS does not suspend.** A device update can run several
  minutes and reads its outcome across reconnects. A `Stopper`, or an await the app cancels,
  cancels a node update, telling each node under way. It stops a device update only while the
  image is sent, ending the update's session on the device, which keeps the image it runs, with
  `Stopped`; from `Installing` on, the update runs to its outcome.
- **A device update needs the device's `Ready`**, from `link.ready`. The link keeps the latest
  one it reads, so after an install it names the new image.
- **A device on another major, or another build of this one, takes an update and nothing else.**
  The two share only the frozen core of the link, which names, updates and restarts the device.
  `link.ready` refuses it with `ReadyError.Incompatible`, carrying both versions and how they
  stand (`Standing`: `Apart` names the older end, `OtherBuild` the same major read as another
  build); `Session.start` refuses it with `StartError.Incompatible` and creates no capture, and
  `hearNodes` and `updateNodes` with `UpdateError.Incompatible`. `updateBridge` updates it, after a
  drop of the link too, which is the fix when the device is older; when the library is older, the
  app is. A device a minor
  apart is captured over, and the view says so as a `Note.BridgeMinorApart`. A capture whose
  device turns incompatible under it shows `Fault.BridgeIncompatible` first, in place of a link
  fault.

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
- **On Android, ask for a larger MTU before completing `connect`.** Android starts a link at 23;
  the device serves 247, and the transport cuts its writes to the MTU it reads from `mtu`.
- **A fix is stamped on this device's clock.** `LocationFix.atMs` is when it was taken, in Unix
  milliseconds; where the platform stamps satellite time, give the wall clock less the fix's age.
  Mock fixes, and fixes without an accuracy or worse than `maxFixAccuracyM()`, are refused
  (`crates/wartui-core/src/feed.rs`).
- **On Android, `altMsl` is `Location.getMslAltitudeMeters()`, API 34 and later.** Below it,
  leave `altMsl` out: `getAltitude()` is a height above the ellipsoid, not above sea level.
- **With the phone's location in the chain, the device's receiver is a bonus.** `View.receiver`
  carries it only while it talks or once it has rejected a line, so a device without one is never
  a "no receiver", and a receiver whose lines fail still raises `Fault.GpsRejects`.
  `View.platform` carries the phone's location state; its `loss` (off, denied, unavailable) is the
  one line worth wording. `View.position` carries the coordinates for a "you are here".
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
```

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
| iOS | 26.0 (the package's platform, and `IPHONEOS_DEPLOYMENT_TARGET`) |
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
on a device. `./gradlew ktlintCheck` checks the format of the hand-written Kotlin, the smoke
test's included, against ktlint's defaults, and `./gradlew ktlintFormat` fixes it. CI runs the
check when the Kotlin or the Gradle project changes.

**An iOS app** adds `swift/` as a local package (Xcode's "Add Package Dependencies", "Add
Local", or `.package(path: "…/crates/wartui-ffi/swift")`) and imports `WartuiCore`. Its test runs
on a simulator: `xcodebuild test -scheme WartuiCore -destination 'platform=iOS Simulator,…'`. CI
builds the package and runs that test when the binding changes, on a PR or on `main`
(`.github/workflows/bindings.yml` lists the paths); any other branch asks for it with
`gh workflow run bindings.yml --ref <branch>`.

**SQLite's temporary storage.** An export and an upload sort through temporary files, and an
upload builds its files in a directory of its own there too. An Android app names their directory
once, before its first export or upload:

```kotlin
Os.setenv("SQLITE_TMPDIR", context.cacheDir.absolutePath, true)
```

Without it, `exportWigleCsv` throws `ExportException.NoTemporaryDirectory`, `prepareUpload`
throws `UploadRefusal.NoTemporaryDirectory`, and `WartuiApp.start` throws `AppException.NoTempDir`,
before any work. The script fails a library whose SQLite is not built to keep temporary storage in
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

`licenses.sh` refuses any other release. CI installs the same one in three places, which change
with it: the `licenses` job in `.github/workflows/wartui.yml`, the `package-ios` job in
`.github/workflows/bindings.yml`, and `.github/actions/android-binding`, which every Android build
in CI goes through, the release's APK included. The `licenses` job runs on
every push and PR, so a dependency change fails it before the merge.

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
crates/wartui-ffi/smoke/run.sh [kotlin|swift|all]    # default all; prints OK <language>
```

It builds the library with the `testing` feature, which adds `WireSim`, a simulated device at the
byte level, `testingNodeImage`, and uploads and release fetches sent to a local listener. It
generates both bindings under `target/ffi-smoke/`, and runs a program in each language: a
simulated capture placed by a pushed fix, its pool moved and its rows exported, and its nodes
updated over the link once it stops, to an image the `testing` feature builds; then a capture over
a loopback `RadioDriver` to a `WireSim` found by `bridgesNearby` and announced by `link.ready`,
which remembers its device through an in-memory `SettingsStore` and keeps a typed-in API key in an
in-memory `SecretStore`; then, with that key, the simulated capture refused for upload as test
data, which contacts nothing; then the `app` stage, a `WartuiApp` whose territory overlay, with
no WDGWars key, asks for one, and that simulates three nodes, scans Wi-Fi and Bluetooth placed by
a pushed fix, stops, and reads the summary. It needs `kotlinc` and `java`, or `swiftc`, on `PATH`,
and fetches JNA and kotlinx-coroutines from Maven Central against pinned digests. CI runs it on
macOS when the binding changes (`.github/workflows/bindings.yml`).

Swift written against the binding needs Swift 6.4 or later, and the smoke program compiles in the
Swift 6 language mode. The generated file itself keeps UniFFI's checks for older compilers.

The Rust tests (`cargo test -p wartui-ffi`) drive the same paths through the crate's API.
