# Wartui for Android

Wartui, package `racing.deadbear.wartui`, runs a wartui device from an Android phone, over the
device's Bluetooth link or a USB cable: it finds and pairs the device, runs a capture, draws its
trail on a map, and shares, saves and uploads the captures. It can also run a capture from the
phone's own radios, with no device ([§ "Capturing with no device"](#capturing-with-no-device)). It
needs Android 13 (API 33, `minSdk` in `gradle/libs.versions.toml`) or later. The [root
`README.md`](../README.md) introduces the device.

This directory is the Gradle project: `:app` is the phone app, and `:wartui-core` the AAR over the
generated binding it builds against ([`crates/wartui-ffi/README.md`](../crates/wartui-ffi/README.md)).

## Installing

| Where | The APK |
|---|---|
| A release | `wartui-android-<tag>-debug.apk`, listed in the release's `SHA256SUMS` |
| A pull request's "Android app" CI run | `wartui-android-<version>-<commit>-debug.apk`, among the run's artifacts |

For a pull request, `<commit>` is the commit CI built, GitHub's merge of the branch into `main`,
which the app's About box shows. When the pull request changes the binding, that APK is for arm64
alone: a phone runs it, and an x86_64 emulator does not. From the run's page in a browser, the download is the APK itself.
`gh run download` unpacks it as a zip into a directory, which does not install, so on the command
line fetch it by its artifact id, which `gh api repos/wowy/wartui/actions/runs/<run>/artifacts`
lists:

```sh
gh api repos/wowy/wartui/actions/artifacts/<id>/zip > wartui-android-<version>-<commit>-debug.apk
```

Check a release's APK against its sums, in the directory both were downloaded to:

```sh
shasum -a 256 --ignore-missing -c SHA256SUMS     # macOS; sha256sum on Linux takes the same flags
```

Then install it with `adb install -r <apk>`, or open it on the phone.

Both are signed with the committed debug key (below), so each updates the other, and any local
debug build, in place, captures and settings kept. A release-signed build (#539) uses another key
and will not update them in place.

### The debug key

`app/debug.keystore` signs every debug build: each machine's, CI's and a release's. It is public
on purpose. Its passwords are Android's defaults (`android`), and it signs debug builds only.
Without it, each machine and each CI run would sign with a key of its own, and Android refuses an
update signed with another key.

### A debug build signed with another key

A debug build signed with another key, such as one built with a machine's own
`~/.android/debug.keystore`, does not update in place: `adb install -r` fails with
`INSTALL_FAILED_UPDATE_INCOMPATIBLE`. Uninstalling it deletes the app's files, captures included,
so copy them off first, then back:

```sh
adb shell am force-stop racing.deadbear.wartui
adb exec-out "run-as racing.deadbear.wartui tar c files/captures files/datastore 2>/dev/null" > wartui-files.tar
tar tvf wartui-files.tar                       # check the captures are in it
adb uninstall racing.deadbear.wartui
adb install wartui-android-….apk
adb shell monkey -p racing.deadbear.wartui 1    # launch once, so its files directory exists
adb shell am force-stop racing.deadbear.wartui
adb shell -T "run-as racing.deadbear.wartui tar x" < wartui-files.tar
adb shell run-as racing.deadbear.wartui ls -l files/captures   # the captures are back
```

| It copies | What it is |
|---|---|
| `files/captures` | The captures |
| `files/datastore` | The settings: the remembered device, the excluded SSIDs and the rest. The phone's own preferences: screen, vibration, units and the map's |

- **Force-stop first**, so no capture's SQLite write-ahead log is mid-write when it is copied.
- **A path the app has not written yet is skipped.** `adb exec-out` mixes the phone's error
  output into the archive, so `2>/dev/null` sits inside the quotes, where it runs on the phone,
  and `tar`'s warning about the missing path goes nowhere.
- **The API keys are not copied.** Each `files/api-keys.*` is sealed by an Android Keystore key that
  the uninstall deletes, so enter them again in Settings, under `api keys`.
- **The map's saved streets are not copied.** `mbgl-offline.db` refills as the map is used.
- **`run-as` needs a debuggable build at both ends**, so this restores into a debug build only.

## Building

1. From the repository's root, build the binding, which fills `wartui-core/generated/`:

   ```sh
   crates/wartui-ffi/package/build.sh android
   ```

   It needs Rust, a JDK, the Android SDK and the NDK
   ([`crates/wartui-ffi/README.md` § "Packaging"](../crates/wartui-ffi/README.md#packaging)), and
   cargo-about 0.9.3, which `package/licenses.sh` runs first to write the Rust crates' license
   notices. It refuses any other release:

   ```sh
   cargo install --locked --features cli cargo-about@0.9.3
   ```

   The build fails on a crate whose license is not in `package/about.toml`'s accepted list. That
   section's "License notices" says what to do. Build it again after any change to the Rust it
   compiles.
2. Build the app:

   ```sh
   cd android
   ./gradlew :app:assembleDebug
   ```

   The APK lands in `app/build/outputs/apk/debug/`.

The build compiles against Android SDK Platform 37.2, `platforms;android-37.2`: Compose 1.13 asks
for 37.1 or later. Install it from Android Studio's SDK Manager, with
`sdkmanager "platforms;android-37.2"`, or with `android sdk install platforms/android-37.2`. CI's
runner images carry it.

`versionName` and `versionCode` come from `[workspace.package] version` in the root `Cargo.toml`,
so one bump moves every front end. The About box in Settings shows the version and the commit
built.

### Supported build hosts

- macOS and x86-64 Linux build everything.
- An arm64 Linux host needs NDK r31 or later, unpacked by hand under `$ANDROID_HOME/ndk/`:
  sdkmanager offers only the x86-64 Linux NDK. Its tools abort on a kernel with 16 KB pages, such
  as Asahi Linux's, so there step 1 runs on another host and its `wartui-core/generated/` is
  copied across. Gradle's `:app` tasks and unit tests run.
- On arm64 Linux, adb comes from the distribution, such as Fedora's `android-tools`. The SDK's
  `platform-tools/` is x86-64 only on Linux.
- The emulator tests and `tools/android/previews.sh` need macOS or an x86-64 Linux host.

### A bench build

A bench build is the debug build plus tools for measuring the app on a phone:

```sh
cd android
./gradlew :app:assembleBench
```

The APK lands in `app/build/outputs/apk/bench/app-bench.apk`. Its Map tab shows the camera's zoom
in the map's bottom-right corner, read at each rest: the zoom, the territory band it falls in
(`hidden`, `merged` or `cells`), and `tap` where a tap selects a territory cell.

It is signed with the debug key, so it updates the installed app in place, captures and settings
kept, and any debug APK goes back over it the same way. No CI run or release builds it: a release
ships the debug build, which shows none of these tools.

It also logs what a bench of the WDGWars territories, phone Wi-Fi, phone Bluetooth and the phone's
cell towers measures. The app's lines are under the `wartui-bench` tag, an event word and then
`key=value` pairs:

| Event | What it measures |
|---|---|
| `tile` | each territory tile answered to the map: its zoom (`z`), the call into the library (`core_ms`), which holds the read, the encoding and the copy into the app, and its size (`bytes`), 0 for one with nothing to draw. It never says which tile |
| `arrived` | the time to screen: from a jump of the camera to the last territory tile parsed (`jump_to_parsed_ms`) and to the first frame after it (`jump_to_shown_ms`), and from the camera's rest to that frame (`rest_to_shown_ms`); the tiles parsed, and the longest frame up to that one and the frames of 33.3 ms or more among them. A rest after a drag or a sweep has the last of the three times alone. It is logged once the camera moves again or the map goes. `arrived none` is a rest that parsed no tile, and a line ending `unfinished` one that ended with a tile still to parse or show |
| `set_selected` | the main thread's time handing the selected cell's outline to the map |
| `frames` | at each camera idle, the frames since the last: count, p50, p90 and p99, frames of 16.7 and 33.3 ms or more, the longest, the most draw calls, buffer memory. A frame's time is MapLibre's CPU time to encode and render it. |
| `display` | the display's refresh rate, at the map's start |
| `wifi` | each Wi-Fi results broadcast while a capture scans: whether the results were updated (`updated`) and whether the app's own scan was outstanding (`own`), the results Android holds and the new ones among them, the new ones' ages at arrival (`age_min`, `age_p50`, `age_p95`, `age_max`), their count and p95 age per band (`g24`, `g5`, `g6`, `g24_p95`, …), whether scans are throttled, and what the feed took or refused as stale or invalid. A line carries counts and milliseconds only, never a network or a place |
| `bt` | about every 10 s while the phone scans Bluetooth: the span (`span_ms`), the results that arrived and the distinct advertisers among them, the results' ages as they are read (`age_p50`, `age_p95`, `age_max`), how many were pushed and what the feed took or refused (`taken`, `stale`, `full`, `invalid`), those skipped as bonded to the phone, those dropped with the app's buffer full, the scans started, and the scan mode. A line carries counts and milliseconds only, never an address, a name or a place |
| `cell` | each request for cell towers while a capture scans: the time from the request to its answer (`answer_ms`), `result=ok` or what failed (`timeout`, `modem`, `refused`, `unavailable`, or `unanswered` with no time after 5 s), and the time since the last answer that held a new stamp (`gap_ms`). An answer's line then has the cells in it and the new ones among them, the new ones' ages at arrival (`age_min`, `age_p50`, `age_p95`, `age_max`), for each technology (`gsm`, `wcdma`, `lte`, `nr`) the cells the phone is registered on and their neighbors, and how many of each have every part of their identity (`lte_reg`, `lte_reg_full`, `lte_nbr`, `lte_nbr_full`, …), and what the feed took or refused as stale or invalid. A line carries counts, technologies and milliseconds only, never a cell's identity, an operator's name or a place |
| `fetching` | how long the overlay's state stayed fetching, from entering it to leaving it, and the bytes the app received over that span. The span holds the settle wait, the plan and every region the view's fetch covers, and the bytes include any map tile fetched meanwhile: a view's time and bytes, not one region's. The library's `fetched WDGWars territories` line times each region. |

No event says a view's last tile has parsed, so `arrived` takes the last one before the camera moves
again. A tile with nothing to draw may never parse, and is then not in the count. When a commit moves
the territories' revision, `arrived` counts the new revision's tiles alone, from the same rest, so
its times then hold the fetch too. Measure over the grid basemap, whose frames hold the territories
alone: turn `streets on the map` off in Settings' `map` page, and the map draws a plain grid that
loads no tiles. A `frames` line's `territory=drawn` means the overlay is on and its layers are on
the map, whether or not a held cell is in view.

The zoom's band is the layers that draw there: `merged` up to zoom 7.5 is the fill alone, though each
cell is drawn by itself from zoom 7.

The library logs at debug: `fetched WDGWars territories` carries a fetch's times, and `built WDGWars
territory tile` a tile's read (`read_ms`) and encoding (`encode_ms`), its size, its cells or runs and
its grid lines. No line carries a coordinate: the library logs a camera and a tile by the zoom alone,
and a tap and a keep without their place (`crates/wartui-mobile/src/map/territory.rs`).

adb places the camera and sets the switch. Each extra is optional, but a place needs all three of
`lat`, `lon` and `zoom`, and a sweep both `to_zoom` and `ms`:

```sh
adb shell am start -n racing.deadbear.wartui/.MainActivity \
  --ef lat <lat> --ef lon <lon> --ef zoom 7 --ez overlay true
adb shell am start -n racing.deadbear.wartui/.MainActivity --ef to_zoom 10 --el ms 3000
```

Either shows the Map tab and stops the map following the phone. A place sets the camera at once, with no ease, so
one intent places it and the only rest it brings is at the place asked for. A sweep zooms about
the map's center over `ms`, from the placed camera when the same intent places one. Any other
build ignores these extras.

`tools/android/territory-bench.sh -s SERIAL -o OUTDIR` then pans the camera (`-m pans`), sweeps the
zoom (`-m zoom`) or waits while you pinch (`-m idle`). Run it over the grid basemap, with no WDGWars
key set: the stored cells still draw, and a camera that rests over a tile never stored asks the
site for nothing. It sets `log.tag.wartui_mobile::map::territory`, and the same with `::tile`
after it, to `D` first: a device that ships `log.tag=I`, as a TCL Tab 8 does, drops the library's
debug lines otherwise, and a reboot clears the properties. It samples the app's memory up to four
times a second, which disturbs frame times: `-M` turns that off for a frame run. It keeps
`gfxinfo.txt`, `bench.log` and `meminfo.csv`, and prints each time's median and p90. `-h` lists its
options.

### On an emulator

Use an arm64 or x86_64 emulator on API 33 or later: the binding ships for those two ABIs. A debug
build's Device tab offers SIMULATE, which runs a simulated 14-node device, so a scan runs with no
hardware. A simulated capture is test data: no site takes it.

## The tabs

| Tab | What it shows and does |
|---|---|
| Device | With no device, the devices found nearby or paired with the phone, FIND DEVICES, the device on the phone's USB port with CONNECT ([§ "Over USB"](#over-usb)), and why the last attempt failed, with its remedy ([§ "Pairing a device"](#pairing-a-device)); an incompatible device's offers UPDATE. While a scan with no device runs, the tab offers none of these and says `this scan has no device: stop it before you connect one`. Once connected, the device's card (link, firmware, uptime, temperature, fan, SD card, pairings, UPDATE with what it brings up to date, and a gear that opens the device settings page), a tile per node slot (tap one for its card and POWER-CYCLE), the `QWIIC GPS receiver` box and its satellites, the faults and notes, and DISCONNECT. While the link is down, the card says `reconnecting`, its uptime reads `uptime unknown` and its pairings line `pairings unknown`, and only the line at the top of every tab says why. While an update runs, its progress shows with STOP, and its outcome stays until DISMISS ([§ "Updating the device"](#updating-the-device)). While a USB link is down with the cable in, the device on USB shows here too, with CONNECT. The device settings page takes the tab's place until BACK or the system back gesture, and stays open while a scan starts or stops. At its top it shows the device on USB with CONNECT, and an update's progress with STOP and its outcome with DISMISS, as the tab does; below them the device's rows (`channels`, `scan plan`, `sparse nodes`, `fan`, `wardrive esp`, `sd debug log`, `sd speed`, `gps update rate`), its SD card and FORMAT SD CARD, behind a confirm, then the pairing box: the pairings the device holds and, over USB, ALLOW A NEW PAIRING, which opens the device's pairing window for 2 minutes; over Bluetooth this phone holds the device's one connection, so the page says to disconnect this phone and power-cycle the device instead; and FORGET ALL PAIRINGS, which forgets every pairing the device keeps, behind a confirm ([§ "Forgetting every pairing"](#forgetting-every-pairing)). A row that takes no tap says why, such as `no device` with the link down. |
| Scan | START WIFI or START WIFI + BT, with a device or from the phone's own radios ([§ "Capturing with no device"](#capturing-with-no-device)). A START that is dim says why, and with no device connected OPEN DEVICE leads to the Device tab. With `wait for gps` on, the scan waits for a fix, and START WITHOUT A FIX skips the wait. While it runs: the unique AP count, the unique BLE count when it was started with Bluetooth, a smaller line such as `~12 cells` when it was started with `phone cell` on ([§ "Phone cell towers"](#phone-cell-towers)), the channel bars (one for every channel, though only some are numbered, more on a wider screen), the nodes, or `no device: this phone's radios only`, a line per receiver on the phone that records, such as `phone Wi-Fi 1,204` or why it records nothing (`phone Bluetooth not allowed`), and the first fault or note, except why the link is down, which the line at the top of the tab says. With only the device's nodes scanning, no receiver line shows. STOP asks first, then the summary: the unique counts, the unique APs per band, how long it ran, the Wi-Fi and BLE sightings, the unique cells and the cell sightings, a line per receiver on the phone, such as `phone Wi-Fi 1,204 sightings`, the file, and the rows written and dropped. A capture started with START WIFI shows no BLE figure, and one started with `phone cell` off no cell figure. The summary's UPLOAD opens the Captures tab with that capture's upload sheet, and nothing is sent until the sheet's own UPLOAD ([§ "Captures"](#captures)); locked, it is dim and says why under it, such as `test data`. The summary stays until DONE. With under 1 GB of storage free, a note says `storage 812 MB free: the capture stops at 256 MB`. Under 256 MB the scan stops itself and shows the summary, which says why, with any device still connected, and START starts nothing and says `not enough space`. The tab says when the scan stops with the screen, and offers GRANT LOCATION, ALLOW PRECISE LOCATION or TURN ON LOCATION when the phone's location is lost. |
| Map | A live map that follows the phone: the running capture's trail, each stretch colored by how many Wi-Fi networks it heard, the phone's position, and the unique AP count. With no scan running it shows the phone's position alone. Dragging the map stops it following; RE-CENTER puts it back on the phone. A saved capture opens from the Captures tab's MAP and shows until LIVE VIEW, a tap on Map from another tab, or a scan's start. A capture that stops while the map is up stays on it. LAYERS opens a sheet with the WDGWars territories switch and the line that says what is in the way, with API KEYS when no WDGWars key is set. With the switch on, each held cell is filled and outlined in its gang's color under the trail, unheld cells are outlined by a gray grid, and a line over the map says when to zoom in or that part of the view has no data ([§ "WDGWars territories"](#wdgwars-territories)). |
| Captures | Every capture, newest first: its size, each site's last upload, and a `running`, `test data` or `unreadable` mark. A row opens to MAP, UPLOAD, SHARE, SAVE TO and DELETE. The running capture's UPLOAD and DELETE are locked, and its database cannot be shared or saved, until it ends. Over the list, UPLOAD ALL NEW, which sends every capture not yet uploaded but the running one, and DELETE ALL, which asks first, then deletes every capture but the running one. |
| Settings | The phone's rows (`wait for gps`, `remember device`, `keep screen on`, `vibrate on link drop`, `phone Wi-Fi` ([§ "Phone Wi-Fi"](#phone-wi-fi)), `phone Bluetooth` ([§ "Phone Bluetooth"](#phone-bluetooth)), `phone cell` where the phone has a cellular radio ([§ "Phone cell towers"](#phone-cell-towers)), `units`) and pages (`map`, `api keys`, `excluded ssids`), and SHOW SKIPPED MESSAGES AGAIN, which brings back each message answered NO THANKS ([§ "Permissions"](#permissions)); `device settings`, which opens the Device tab's device settings page while a device is connected, and with none is dim and says `connect a device to change its settings`; About, with the version and OPEN-SOURCE LICENSES: the hand-kept list (`res/raw/licenses.txt`: the fonts, the Android and Kotlin libraries and the map data), then the notices of the Rust crates the library links, which the AAR carries as an asset. The `map` page holds the streets' choices, the streets' `save for offline` while streets are on (its distance and what a download there takes, what it does to the areas saved, REFRESH, its progress with CANCEL while it runs, how the last one ended, the areas the phone holds and a row for each with REMOVE, [§ "The map's basemap"](#the-maps-basemap)), and the WDGWars territories box: the switch, `refresh after`, the data's age, a running fetch's line and CANCEL, and the line when something is in the way, which leads to `api keys` when no WDGWars key is set. With the switch on and a key set, the box holds `save for offline` too: its distance, REFRESH, its progress with CANCEL while it runs, how the last one ended, and what the phone holds ([§ "WDGWars territories"](#wdgwars-territories)). |

A node deaf on a channel reads `deaf on 48` on its tile. A scan recalibrates it once, and the
faults and notes say `N10 was deaf on 48; recalibrated`, or `N10 still deaf on 48 after
recalibrating: tap N10 on the Device tab and POWER-CYCLE` when it is deaf again. The
terminal's manual has the rule
([§ "A node deaf on a channel"](../crates/wartui/README.md#a-node-deaf-on-a-channel)).

The device's rows are staged on the device settings page. Once a row moves, APPLY and DISCARD float
over the bottom of the page: APPLY sends and saves the staged rows, DISCARD drops them, and the two
go once nothing is staged. With the link down APPLY sends and saves nothing, says `the device is not
connected, so nothing was applied`, and keeps the rows staged for another APPLY once the link is
back. Leaving the page with BACK or the phone's back gesture discards them
and returns to where the page was opened from: the Device tab, or the Settings tab when its
`device settings` row opened it.
Switching tabs leaves the page open and the rows staged, and while any are staged the Device tab
reads `Device*`, whichever tab is open. Every row on the Settings tab, `wait for gps` and `remember
device` included, the API keys and the excluded SSIDs take effect at once.

An API key typed but not yet SET survives the phone turning, but not leaving the page or the app
being closed. SET puts the keyboard away, so the other keys' fields show.

### Settings that cannot be read

One setting that cannot be used costs that setting alone. The app goes back to its default, and a
line at the top of the Settings tab says so until the next launch. A lost API key's line stays until
a new key is set.

The excluded SSIDs are the exception, since an empty list would record the networks you excluded.
While they cannot be read:

- Both STARTs, UPLOAD and the CSV share are locked, and say why. A capture's database can still be
  shared: it is shared whole, whatever the list holds.
- The `excluded ssids` page offers START NEW LIST alone. It asks first, then saves an empty list,
  which ends the locks. Add your networks again before you scan.

A settings file that is damaged loses every setting in it. The excluded SSIDs then read as a list
that cannot be read, and the rest go back to their defaults with no line of their own.

## Capturing with no device

With no device connected, the Scan tab starts a capture from the phone's own radios. It says
`no device connected: this phone's radios only` before the start, and
`no device: this phone's radios only` while the capture runs.

The switches in the Settings tab's phone box choose the radios:

| To start | These must be on |
|---|---|
| START WIFI | `phone Wi-Fi` or `phone cell` |
| START WIFI + BT | `phone Wi-Fi` or `phone cell`, and `phone Bluetooth` |

A START that lacks one is dim and names it, such as `turn on phone Bluetooth in Settings, or connect
a device`. With `phone cell` on and `phone Wi-Fi` off, either START records no Wi-Fi, and the tab
reads `scan cell` or `scan cell + bt`.

The phone's location places every row, so START asks for precise location, and START WIFI + BT for
Bluetooth next, as they do with a device ([§ "Permissions"](#permissions)). The file is an ordinary
capture, shared, saved and uploaded as any other is.

- **A device never joins a running capture.** The Device tab connects nothing until you stop it. A
  device plugged in meanwhile connects once you tap DONE on the summary, if Android already lets
  Wartui use it ([§ "Over USB"](#over-usb)).
- **The phone's radios never replace a device that does not answer.** While Wartui connects to one,
  both STARTs are dim and say `the device has not answered yet: to scan with this phone's radios
  only, tap CANCEL on the Device tab first`.
- **The device's settings stay locked.** `device settings`, on the Settings tab, says `connect a
  device to change its settings`.

## Pairing a device

1. On the Device tab, tap FIND DEVICES. Each device heard is listed as `wartui 96:C4`, its last two
   octets, and the one the settings remember is marked `remembered`. Android limits how often an
   app starts a scan, so FIND DEVICES counts down (`FIND DEVICES IN 12 s`) while another would be
   refused.
2. Tap the device. The `connecting` box lists the steps; CANCEL leaves.
3. The first time, the device takes this phone only inside its pairing window: power-cycle it and
   connect within 2 minutes, or open its pairing window from a phone or computer on its DATA port.
   On a phone linked over USB, that's the gear on the Device tab's device card, then ALLOW A NEW
   PAIRING on the device settings page.
   Android then shows a pairing request, sometimes only as a notification. Accept it.
4. Once the device answers, its card shows. With `remember device` on, Wartui connects at each
   launch to a device it has reached over Bluetooth before, whichever link it used last. Turning the
   row off forgets the device. A device on USB connects by itself too, once Android lets Wartui use
   it ([§ "Over USB"](#over-usb)).

Wartui never pairs on a connect it makes by itself: its connect at launch, or a reconnect after the
link drops. Only tapping a device, or TRY AGAIN, may bring up a pairing request. If the device is
forgotten in Android's Bluetooth settings, the link ends, and the Device tab says
`this phone forgot the device`. The device takes a new pairing only inside its pairing window:
power-cycle it and tap TRY AGAIN within 2 minutes, or open its pairing window first from a phone or
computer on its DATA port.

When a connection fails, the `not connected` box says why
([§ "Over USB"](#over-usb) has a USB connection's own lines):

| It says | What to do |
|---|---|
| `Bluetooth is off` | TURN ON BLUETOOTH |
| `wartui needs Bluetooth permission to reach the device` | ALLOW BLUETOOTH. Once refused for good, it opens the app's settings. |
| `wartui needs precise location to find the device over Bluetooth` | ALLOW PRECISE LOCATION. Once refused for good, it opens the app's settings. |
| `location is off, so this phone cannot find the device over Bluetooth` | TURN ON LOCATION, which opens Android's location settings, then TRY AGAIN or FIND DEVICES. |
| `this phone has no Bluetooth` | Nothing: use a phone that has it. |
| `no wartui device is advertising` | Power the device and come closer. Another phone or computer may already be connected to it. Then FIND DEVICES again. |
| `the device is not answering` | Power the device and come closer. If another phone or computer is using it, over Bluetooth or USB, disconnect it there. Wartui keeps trying by itself, and TRY AGAIN starts over. |
| `accept the pairing request on this phone` | Accept it, from the notification shade if Android put it there. |
| `the pairing request was not accepted` | The request was declined, or left unanswered. TRY AGAIN, and accept it. Wartui does not ask again by itself. |
| `connected, but the device has not answered` | If the device is in use over USB, disconnect USB and wait 15 s. |
| `the device refused this phone` | Power-cycle the device and connect within 2 minutes, or open its pairing window from a phone or computer on its DATA port. If this phone was paired before, forget the device in BLUETOOTH SETTINGS first. |
| `the device may have refused this phone` | Come closer, then do as for `the device refused this phone`. The link dropped as the phone paired: a device outside its pairing window does that, and so does a loss of range. |
| `forget the device in Bluetooth settings, then pair again` | The device has no pairing with this phone: forget it in BLUETOOTH SETTINGS, then pair again. |
| `this phone forgot the device` | Power-cycle the device and tap TRY AGAIN within 2 minutes, then accept the pairing request, or open its pairing window first from a phone or computer on its DATA port. |
| `the link closed` | TRY AGAIN |
| `the device runs firmware …, and this app …` | When the device is the older end, tap UPDATE ([§ "Updating the device"](#updating-the-device)). Otherwise, update the app. |
| `the Bluetooth connection to XX:YY dropped before the device answered`, or `XX:YY connected over Bluetooth but did not answer` | TRY AGAIN. If it repeats, power-cycle the device. |
| `XX:YY did not answer as a wartui device over Bluetooth` | TRY AGAIN. |
| `the Bluetooth connection dropped`, or `the device stopped answering over Bluetooth` | Come closer. TRY AGAIN. |
| `Bluetooth is not responding on this phone` | Turn Bluetooth off and on, then TRY AGAIN. |
| `the search for devices failed`, or `could not connect to the device` | TRY AGAIN. |

`XX:YY` is the end of the device's address. Android's own account of a failure, with its status
number, goes to the phone's log (`adb logcat`) and never to the screen: attach the log to a bug
report.

### Forgetting every pairing

FORGET ALL PAIRINGS, on the device settings page behind the gear on the device's card, forgets every
phone and computer the device is paired with. It asks first, and it takes a tap only while no
capture or update runs and the link is up.

- **Over Bluetooth**, the device ends this phone's link, and the Device tab says `forget the
  device in Bluetooth settings, then pair again` with BLUETOOTH SETTINGS. Forget the device there,
  then on the Device tab tap FIND DEVICES and the device, and accept the pairing request. Wartui
  cannot remove Android's pairing itself.
- **Over USB**, the link stays, and the card reads `0 of 4 pairings used`. Wartui then
  does not connect over Bluetooth at launch until this phone pairs again.

Every other phone and computer must forget the device in its own Bluetooth settings and pair again
inside the pairing window. With no pairing kept, the window stays open until one pairs.

## Over USB

A phone that can host USB devices runs the device over a cable, with no pairing.

1. Power the device from its own supply. The phone's port is for data only.
2. Plug the cable into the phone and into the device's DATA port. Android may offer to open Wartui
   for the device. Another app on the phone that handles USB serial devices may be offered too: pick
   Wartui. Accepting lets Wartui use the device, and Wartui connects to it.
3. If Android offers nothing, or you dismissed the offer, `device on USB` shows on the Device tab
   with CONNECT. Tap it, and accept if Android asks whether to let Wartui use the device.

**To have each plug connect with no tap, pick Wartui and "always" when Android offers it.** Without
"always", Android may ask again at the next plug.

**Wartui connects over USB by itself whenever Android already lets it use the device**: at launch
with the cable in, at a plug, and as you accept Android's offer.

- It never raises Android's question by itself while no device is connected. That is CONNECT's.
- It replaces a Bluetooth connection being made, the one at launch included.
- With the cable in and the device not yet allowed, Wartui connects over Bluetooth at launch if it
  has before. `device on USB` offers CONNECT until Bluetooth connects. Tapping it stops the
  Bluetooth connect, so USB takes the link once you accept Android's question. If you refuse,
  nothing connects until you choose again.
- It connects nothing during a capture with no device, or at its summary. A device plugged in
  meanwhile connects once you tap DONE on the summary, with no replug. CONNECT works at the summary
  too. If you connect another device from the summary, the one on USB waits for CONNECT or a replug.
- It leaves a connected device alone. To move from Bluetooth to USB, DISCONNECT, then tap CONNECT.
- It tries once each time the device is plugged in. After DISCONNECT, CANCEL or a failure, tap
  CONNECT, or unplug the device and plug it back in.
- With two devices plugged in it waits until you unplug one.

While Wartui runs the device over USB, no other phone or computer can use it over Bluetooth. ALLOW
A NEW PAIRING, under the device card's gear, works over USB, to pair a phone for later.

**A cable pulled during a capture ends nothing.** The link reads down, and the phone buzzes with
`vibrate on link drop` on. Plug the cable back in and the same capture runs on, without what
the nodes heard while the cable was out. Android may ask again whether to let Wartui use the device,
and the link stays down until it is accepted. While the link is down and the cable is in, the
connected screen shows the `device on USB` box too. After a refusal or a failure, tap its CONNECT to
try again.

The `device on USB` box says why the device is not in use. Once you plug the device in again, Wartui
may connect by itself before you tap:

| It says | What to do |
|---|---|
| `Android's permission was refused: CONNECT asks again` | CONNECT, and accept. |
| `unplug one to connect the other`, under `two devices on USB` | Leave one device plugged in. |
| `the phone did not open the device: unplug it and plug it back in` | Plug it in again, then CONNECT. |
| `the USB connection cannot be used: unplug the device and plug it back in` | Plug it in again, then CONNECT. |
| `the device cannot be used over USB`, over `this is not a wartui device's DATA port` | Move the cable to the device's DATA port, then CONNECT. |
| `the device cannot be used over USB`, over `the USB device did not open: unplug it and plug it back in` or `the device did not give its serial number: unplug it and plug it back in` | Plug it in again, then CONNECT. |

**CONNECT stays dim while Android's question is up.** If the question is out of sight, as when
Wartui was left with it up, unplug the device and plug it back in, then CONNECT. Until then Wartui
holds back its other permission requests, so a button that needs one may seem to do nothing.

When a USB connection fails, the `not connected` box says why, with TRY AGAIN, which connects over
USB again:

| It says | What to do |
|---|---|
| `no device on the USB port: check its cable goes to the device's DATA port` | Move the cable to DATA, then TRY AGAIN. |
| `the USB connection dropped` | Check the cable, then TRY AGAIN. |
| `the device is unplugged` | Plug it in, then TRY AGAIN. |
| `the phone refused the USB port: unplug the device and plug it back in` | Plug it in again, then TRY AGAIN. |
| `the USB port did not open: unplug the device and plug it back in` | Plug it in again, then TRY AGAIN. |
| `the phone's USB port could not be read: unplug the device and plug it back in` | Plug it in again, then TRY AGAIN. |
| `the device did not answer` | TRY AGAIN. If it stays silent, power-cycle the device. |

TRY AGAIN with nothing plugged in answers `no device is on the phone's USB port`.

## Updating the device

UPDATE brings the device, then its nodes, to the release Wartui was built from. It shows on the
device's card with what it brings up to date (`device 0.6.0 -> 0.7.0`, `13 nodes 0.1.0 -> 0.2.0`),
and on the `not connected` box of a device too old for the app. It asks first, and says what the
update does to the device and the nodes. It runs over the link Wartui holds, Bluetooth or USB.
USB is the sturdier.

It fetches the device's and the nodes' app-only images and `SHA256SUMS` from that release on GitHub,
and checks each image against them. It keeps them in the app's files, under `firmware/<tag>/`, and
deletes any other release's. So it needs a network once per release, and a second device updates
with none.

UPDATE is locked, with the reason in its place, when:

- the build names no release: a build made locally or by CI, rather than for a release;
- a capture runs;
- the link is down;
- the device runs newer firmware than the app: update the app first.

While the update runs, the `updating` box shows the step, then a line for the device and each node.
STOP asks first. What a stop leaves:

| Stopped during | What it leaves |
|---|---|
| The download | Nothing was sent. |
| The device's firmware being sent | The device keeps its own firmware. |
| The device installing its firmware | STOP is locked: the update runs to its end. |
| The nodes' | Every node still has working firmware. |

The update runs on with the screen off. Its notification shows the step and how far it has got
(`updating 7 nodes`, `2 of 7 done, 41%`), and a tap opens the Device tab. It has no STOP: STOP is
on the Device tab.

The `update` box says how it ended, and stays until DISMISS. A node that ends `updated to 0.2.0, but
its radio is off: restart the device` has the new firmware but scans nothing. A device whose update
failed and needs a computer says so: connect it to one at its DATA port and run `wartui update-device`
([`crates/wartui/README.md` § "Updating"](../crates/wartui/README.md#updating)).

## Permissions

Wartui asks for a permission only when the operator does something that needs it, never at
launch. A remembered device, or one on USB that Android already lets Wartui use, connects at launch
with nobody having acted, so that asks for nothing.

| Permission | Why | When it is asked |
|---|---|---|
| `BLUETOOTH_SCAN`, `BLUETOOTH_CONNECT` | To find the device and link to it, and for the phone's own Bluetooth scans while `phone Bluetooth` is on. | FIND DEVICES, a tap on a device or TRY AGAIN over Bluetooth, and START WIFI + BT with `phone Bluetooth` on, after location, while never asked. A message saying why comes first: CONTINUE opens Android's dialog, NO THANKS asks nothing until Settings' SHOW SKIPPED MESSAGES AGAIN, and swiping the message away answers nothing. Either way the action goes on. ALLOW BLUETOOTH then asks Android directly, or opens the app's settings where Android asks no more: on the Device tab when a connect over Bluetooth lacks the grant, and on the Scan tab when `phone Bluetooth` does. SIMULATE and USB ask nothing. |
| `ACCESS_FINE_LOCATION`, `ACCESS_COARSE_LOCATION` | The phone's location places a capture's rows where the device has no receiver, and every row of a capture with no device, and centers each `save for offline` download, the streets' and the territories'. Only precise location feeds the capture. Finding the device over Bluetooth, `phone Wi-Fi`, `phone Bluetooth` and `phone cell` need precise location too: without it Android gives the app no scan results and no cell towers. A remembered device connects without it, and so does one on USB. Nothing runs location in the background. | Start, Start without a fix, opening the Map tab and either `save for offline` REFRESH, and, once Bluetooth is granted, FIND DEVICES, a tap on a device or TRY AGAIN over Bluetooth, while never asked. A message saying why comes first: CONTINUE opens Android's dialog, NO THANKS asks nothing until Settings' SHOW SKIPPED MESSAGES AGAIN, and swiping the message away answers nothing. The Scan tab's GRANT LOCATION or ALLOW PRECISE LOCATION and the Device tab's ALLOW PRECISE LOCATION ask Android directly. SIMULATE and USB ask nothing. |
| `POST_NOTIFICATIONS` | The notification of a capture or an update. Each runs without it. | Start and Start without a fix, after location and Bluetooth, and UPDATE's confirm, while never asked. A message saying why comes first: CONTINUE opens Android's dialog, NO THANKS asks nothing until Settings' SHOW SKIPPED MESSAGES AGAIN, and swiping the message away answers nothing. |
| The device on USB | To use the device over a cable. It is Android's grant of that one device, not a permission in the app's settings, and Android may ask again after the device is unplugged. | CONNECT on `device on USB` or TRY AGAIN after a USB problem, and a cable plugged back in while the link is over USB, whenever Android has not granted the device. Accepting Android's offer to open Wartui grants it too. |
| `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_LOCATION`, `FOREGROUND_SERVICE_CONNECTED_DEVICE` | The service that keeps a capture or an update running with the screen off, the phone's Wi-Fi and Bluetooth scans and its requests for cell towers included. Its types follow the grants and the link: location while precise location is granted, connected device while Bluetooth is, or while the link is over USB. With neither, the scan stops with the screen, and the Scan tab says so. Location alone is enough for a capture with no device. During an update it runs as connected device alone, whatever the location grant: an update places nothing. | Never: granted at install. |
| `ACCESS_WIFI_STATE`, `CHANGE_WIFI_STATE` | The phone's own Wi-Fi scans while `phone Wi-Fi` is on: starting a scan, reading its results, and reading whether Android throttles the scans. | Never: granted at install. |
| `WAKE_LOCK` | The service's partial wake lock while a capture or an update runs. | Never: granted at install. |
| `VIBRATE` | The buzz when the link to the device drops during a capture, and when it returns. | Never: granted at install. |
| `INTERNET` | Street tiles, WDGWars territories and uploads. | Never: it is not a runtime permission. |
| `ACCESS_NETWORK_STATE` | Whether the phone has a network, so the map asks again for the tiles it lacks as one returns. | Never: granted at install. |

An action asks only until the operator answers: a dismissed dialog answers nothing, so the next
action asks again. The messages before each dialog work the same way when swiped away. NO THANKS
on one is kept on the phone, so it stays down until SHOW SKIPPED MESSAGES AGAIN, in the Settings
tab's phone box, shows it the next time Wartui asks. After a refusal, the remedy buttons above are
the way back.

Wartui asks for no storage permission: SAVE TO goes through Android's own file picker.

## Phone Wi-Fi

With `phone Wi-Fi` on, in the Settings tab's phone box, each capture adds the networks the phone's
own Wi-Fi hears to the device's, or records them alone with no device. The phone hears every band it
has, 6 GHz included, but only on 6 GHz's preferred scanning channels: that is how Android lets an
app scan there. The switch holds from the next Start, so a capture started with it off records none
from the phone.

Android lets an app scan Wi-Fi about 4 times every 2 minutes. At driving speed, the phone misses
the networks between scans and places the rest less well. Turning `phone Wi-Fi` on while that
throttling is on raises a sheet that says so:

| Developer options | The sheet offers |
|---|---|
| Shown | OPEN DEVELOPER OPTIONS: turn off Wi-Fi scan throttling, under Networking |
| Hidden | OPEN ABOUT PHONE: tap Build number 7 times, and Developer options show |

NOT NOW, or swiping the sheet away, closes it and leaves the switch on. While the switch and the
throttling are both on, a note under the switch says `Wi-Fi scan throttling is on: the phone scans
about every 30 seconds`, and Wartui scans every 32 seconds. With it off, Wartui starts each scan
as the last one's results arrive, about every 4 seconds. Coming back to the tab reads the
throttling again, so the note clears once it is off. Turning Developer options off turns the
throttling back on.

With the screen off, the capture's service keeps the scans going while it holds precise location.
Android's deep idle, which a phone parked a while with its screen off enters, stops them.

While a capture runs, the Scan tab's line for the receiver says what it does:

| It says | What it means |
|---|---|
| `phone Wi-Fi 1,204` | It records: the networks it added so far |
| `phone Wi-Fi waiting` | Android holds its scans back |
| `phone Wi-Fi can't scan: Wi-Fi or location is off` | Location, or Wi-Fi and its scanning, is switched off |
| `phone Wi-Fi not allowed` | Precise location is not granted |
| `phone Wi-Fi no radio` | The phone has no Wi-Fi |
| `phone Wi-Fi not answering` | It has said nothing for 30 seconds |

## Phone Bluetooth

With `phone Bluetooth` on, in the Settings tab's phone box, a capture started with START WIFI + BT
takes its Bluetooth from the phone, so every node scans Wi-Fi. With no device, START WIFI + BT needs
it on. The switch is off until you turn it on, and takes effect the next time you start a capture. A
capture started with START WIFI scans no Bluetooth either way.

The phone has Bluetooth for the whole capture, and the nodes scan Wi-Fi from its start. The nodes
never step in: while the phone cannot scan, the capture records no Bluetooth, and the Scan tab's
`phone Bluetooth` line says why. The phone scans again once it can. If the line's count stops rising
as you pass new devices, the phone may have stopped hearing them. To use the nodes instead, stop the
capture, turn `phone Bluetooth` off and start again. With a device, the Scan tab reads
`scan wifi + bt` throughout.

The phone needs Bluetooth and precise location granted, and both switched on. START WIFI + BT asks
for each one never asked ([§ "Permissions"](#permissions)). If you refused Bluetooth, or answered its
message with NO THANKS, the Scan tab offers ALLOW BLUETOOTH: before a start while the switch is on,
and during a capture that takes its Bluetooth from the phone. A capture running picks Bluetooth up
once you allow it, with no restart.

With the screen off, the capture's service keeps the scan going while it holds precise location.

Devices paired with the phone, such as your headphones or watch, are never recorded: Android can
report one under its permanent address, which names your own hardware. One you pair during a capture
is left out from then on. While Android does not say which devices are paired, the phone records no
Bluetooth, and the line reads `waiting`.

While a capture runs, the Scan tab's line for the receiver says what it does:

| It says | What it means |
|---|---|
| `phone Bluetooth 1,204` | It records: the devices it added so far |
| `phone Bluetooth waiting` | It has heard nothing yet, Android holds its scan back, the scan failed and is tried again, or Android does not say which devices are paired |
| `phone Bluetooth can't scan: Bluetooth or location is off` | Bluetooth or location is switched off |
| `phone Bluetooth not allowed` | Bluetooth or precise location is not granted. ALLOW BLUETOOTH shows under it while Bluetooth is not |
| `phone Bluetooth no radio` | The phone has no Bluetooth LE |
| `phone Bluetooth not answering` | It has said nothing for 30 seconds |

## Phone cell towers

With `phone cell` on, in the Settings tab's phone box, each capture adds the cell towers the phone
hears: 2G, 3G, 4G and 5G. The device's nodes hear none. The switch is on until you turn it off, and
takes effect the next time you start a capture, with START WIFI or START WIFI + BT. The towers go
with the capture's other rows, in its WiGLE CSV and its uploads. A phone or tablet with no cellular
radio has no such switch, and its captures have no cell figures.

It needs precise location granted and location on, and no permission of its own. Android refreshes
its cells about every 2 seconds while the phone charges with its screen on, and about every 10
seconds otherwise, so keep both on for a drive. The phone also hears towers it cannot name, most of
the neighbors of the one it uses, and those are not recorded.

While a capture runs, the Scan tab shows how many different towers it has heard, an estimate, as a
line such as `~12 cells` under the big counts. A tower adds nothing to the unique APs, the unique
BLE or the channel bars. The capture's summary has them as `unique cells` and `cell sightings`: a
tower heard again counts as another sighting once it is recorded again.

With the screen off, the capture's service keeps the requests going while it holds precise
location.

While a capture runs, the Scan tab's line for the receiver says what it does:

| It says | What it means |
|---|---|
| `phone cell 31` | It records: the sightings it added so far |
| `phone cell waiting` | The phone has not answered, or has answered with errors, for 10 seconds |
| `phone cell can't scan: airplane mode is on or location is off` | Airplane mode is on, or location is switched off |
| `phone cell not allowed` | Precise location is not granted |
| `phone cell not answering` | It has said nothing for 30 seconds |

## Captures

Each capture is a SQLite file named for the second it started, `wartui-2026-12-06-21-14-07.db`,
in `files/captures`, the app's private storage. The app allows no backup (`allowBackup="false"`), so
captures and API keys leave the phone only as the operator sends them:

| Button | Where the capture goes |
|---|---|
| SHARE | Android's share sheet: the database or the WiGLE CSV |
| SAVE TO | Android's file picker: the database or the WiGLE CSV, to a folder the operator picks |
| UPLOAD, UPLOAD ALL NEW, and UPLOAD on the Scan tab's summary | WDGWars and WiGLE, with the keys in Settings' `api keys`. The upload sheet shows what goes; nothing is sent until its UPLOAD. Under each site's name it then counts what has been sent, `sending 9.2 / 18.4 MB`, and says `waiting for confirmation` until the site answers. A capture is uploaded after it ends, once to each site; one cut off by a crash or a dead battery can be uploaded too. Test data is never uploaded. |

SHARE and SAVE TO build the WiGLE CSV, gzipped (`wartui-2026-12-06-21-14-07.csv.gz`), each time you
pick it. It holds the capture as it is then, without the SSIDs excluded then. It is a temporary file
in the app's cache, under `cache/shares`. Once it is over a day old, Wartui removes it at its next
start or the next CSV it builds.

## The map's basemap

The Map tab draws its trail over OpenFreeMap's street tiles while `streets on the map` is on, as
it is by default, and over a plain grid, which fetches nothing, while it is off. Settings' `map`
page holds the choices.

- **What the tile host sees**: the phone's IP address and which tiles the map views, which says
  roughly where the phone is.
- **The saved streets**: the tiles the map has shown stay on the phone, up to `saved streets`,
  50 MB, 100 MB (the default) or 200 MB, so a drive through them draws with no signal. CLEAR
  deletes them, and so does turning streets off. The size the page shows counts the offline
  streets too.
- **Offline streets**: REFRESH, under the streets' `save for offline` on the `map` page, downloads
  the streets within the chosen distance of the phone, so the map draws them with no network. Its
  limits are OpenFreeMap's terms for one download: at most 3,000 tiles and 50 MB, with at most 4
  requests at once. So it saves every zoom up to the highest that fits in 3,000 tiles, and a wider
  distance has less detail; the line under the distance says how far in it reaches. It stops at
  50 MB. CANCEL ends it.
- **The five areas**: the phone holds up to five offline areas, one for each download. A download
  whose center lies within a quarter of an area's distance of that area's center replaces it,
  whatever its own distance. Any other adds an area, and with five saved it replaces the oldest. An
  area is replaced only once the new download finishes or stops at 50 MB: a failed or canceled one
  leaves every area as it was. The line under the distance's estimate says what REFRESH would do:
  `saving here adds an area`, `saving here replaces the area saved 3 days ago`, or `5 areas saved;
  saving here replaces the oldest, saved 12 days ago`.
- **What is saved**: under REFRESH come the areas' total, `3 of 5 offline areas saved, 112.4 MB`,
  and a row for each area, newest first: its age, distance, tiles and size, and how far it lies from
  the phone, `saved 3 days ago, 50 mi, 2,475 tiles to zoom 13, 31.2 MB, 120 mi away`, or `here` for
  an area a download there would replace. The rows are on screen only: no log line says where an area
  is, and no place name is looked up. A row's REMOVE asks first, and removes that area alone. It
  takes no tap while a download waits or runs, and while a removal runs neither REFRESH nor any
  REMOVE does. The offline streets sit on top of `saved streets`, up to 250 MB more, plus 50 MB
  while a download runs, and no tile the map shows evicts them. CLEAR deletes every area, and so does
  turning streets off; CLEAR during a download cancels it first.
- **How a download runs**: like the territories', it centers on the phone's position, waits up to 2
  minutes for one, and asks for the location permission if it has never been asked. MapLibre fetches
  each zoom row by row, lowest zoom first, so a download stopped at 50 MB holds the lower zooms and
  only part of the top zoom. MapLibre tries a failed request again on its own, so a download fails
  only after 30 s with no progress, whether a request failed or none answered. Each logs two lines
  under `wartui-map`: `streets keep started: zoom 0-13, 2475 tiles`, then how it ended, with its
  tiles and bytes. No line names where.
- **The tile path**: the map asks for OpenFreeMap's latest planet tiles by a stable path,
  `planet/latest`, so the saved streets keep drawing offline across OpenFreeMap's weekly builds.
- **The log**: each request reaching the network logs one line under the tag `wartui-map`,
  `map request: tile from tiles.openfreemap.org`, naming its kind and host and never its tile.
  `map errors in the log`, off by default, adds MapLibre's own error lines, which can name a tile.
  The territories' tiles come from the phone, so they log no such line. While the territories are on,
  the map asks for street tiles with no network too, and each try logs its line.

## WDGWars territories

The Map tab can show WDGWars territories. The overlay is off until the operator turns it on, on
the Settings tab's `map` page or under the map's LAYERS.

- **What the app fetches**: the territories around the map's view, from zoom 6 in. For the view
  it asks only while the Map tab is on screen, the overlay is on and a WDGWars key is set in
  `api keys`. It sends the key as an upload does. A view's fetch is a few kB, so it fetches on any
  network and does not check which one the phone is on.
- **What it keeps**: the territories fetched stay on the phone in `territories.db`, in the app's
  files. It is a cache, not a capture: no share, save or upload takes it.
- **When it asks again**: a territory the phone holds is asked for again once it is older than
  `refresh after`, 30 min to 24 h, 3 h by default, while the map shows it.
- **Save for offline**: REFRESH, under `save for offline` on the `map` page, fetches every tile
  within the chosen distance of the phone's position not fetched in the last 5 minutes, into the
  same cache the map draws from, so the map draws them with no network. It needs the overlay on
  and a WDGWars key, but not the Map tab on screen. It centers on the phone's location, which the
  app follows while the `map` page shows `save for offline`; the first REFRESH asks for the location
  permission if it has never been asked. With no position yet, it waits up to 2 minutes for one,
  saying why the phone gives none, such as location turned off, and CANCEL ends the wait. Pressed
  again elsewhere, it refreshes around the new position. The street tiles are not part of it: they
  have a `save for offline` of their own ([§ "The map's basemap"](#the-maps-basemap)).
  There is no REFRESH for the map's view: its tiles are asked for again as they
  pass `refresh after`.
- **What it needs**: `INTERNET`, and location for REFRESH under `save for offline`.

What the Map tab draws:

- **From zoom 6 in**, each held cell as a translucent fill in its gang's color, under the trail and
  the phone's position. Below zoom 7 a gang's adjacent cells in a row are drawn as one run, and from
  zoom 7 in each cell is drawn alone.
- **From zoom 7.5 in**, a thin outline around each cell in its gang's color, and unheld cells
  outlined by a light gray grid.
- **Zoomed out past zoom 6**, nothing, and a line over the map says to zoom in.
- **Where the phone holds no territories**, nothing, not even the gray grid, and a line over the
  map says part of the view has no data.
- **While a fetch runs**, the cells already drawn. The new ones replace them once it lands and the
  map has loaded them, with no blank between.
- **With no network**, every territory the phone holds, whatever its age. The map reads them from the
  phone itself. Street tiles the phone has not saved fail meanwhile, and MapLibre, which draws the
  map, does not ask for a failed tile again by itself. So when a network returns, the app has it ask
  again, and for the next minute again for any that still fail, after 1 s and then less and less
  often. The streets blink each time.
- **A tap on a held cell**, from zoom 9 in, outlines it in yellow and shows its gang and AP count
  in a box over the map, under its lines. A second tap on that cell hides them, and so does a tap
  on an unheld cell or where the phone holds no territories. Further out a tap selects nothing,
  but any tap hides a selected cell, and zooming out past zoom 6 hides it too. A tap never
  stops the map following the phone.

## Previews

```sh
tools/android/previews.sh OUT_DIR
```

It renders every Compose `@Preview` in `:app` to a PNG, with no device, through the `android` CLI.
It needs that CLI on `PATH` and an Android SDK. CI renders none.

## Tests

| Command, in `android/` | What it runs |
|---|---|
| `./gradlew :app:testDebugUnitTest` | The app's JVM tests: the ViewModels, the permission, USB, service, map, phone Wi-Fi, phone Bluetooth and phone cell rules, and the GATT driver against a scripted phone |
| `./gradlew :app:connectedDebugAndroidTest` | On a running emulator: a simulated scan by touch and its summary (`AppScanTest`), its capture listed, its share sheet, and its deletion (`AppCapturesTest`), the files a share may read (`FileProviderTest`), the Map tab's grid style and its return to the live map from a saved capture (`MapTabTest`), the Settings pages' fields (`SettingsFieldsTest`), the device settings page and the Settings tab's way to it (`DeviceSettingsPageTest`), its `phone cell` switch with a cellular radio and without (`SettingsTabTest`), a streets keep's download through MapLibre against a tile host on the emulator itself, which no request leaves (`StreetsKeepTest`), the kit's bottom sheet refusing a swipe, back and a tap outside it while undismissable and taking them after, and opening whole (`WartuiSheetTest`), the location message's bold word (`LocationWhyTest`), the Keystore's key store (`KeystoreSecretStoreTest`), and a Wi-Fi scan on the emulator's virtual radio, its broadcasts and results (`AndroidWifiScannerTest`), and the start of a filtered Bluetooth scan, on an emulator that has Bluetooth (`AndroidBluetoothScannerTest`), and a request for cells to the emulator's virtual modem (`AndroidCellScannerTest`). Nothing uploads. |
| `./gradlew :wartui-core:connectedAndroidTest` | On a running emulator: the shipped binding on ART |
| `./gradlew ktlintCheck` | The Kotlin's format; `ktlintFormat` fixes it |

CI's `.github/workflows/android-app.yml` has a job for each half: one builds the app, runs its unit
tests and uploads the debug APK, and the other runs both suites on an emulator.

## Updating dependencies

Every version is named once, in `gradle/libs.versions.toml`. Gradle checks every artifact against
`gradle/verification-metadata.xml`, and Dependabot's Gradle pull requests do not update that file,
so each fails until it is regenerated on its branch and committed. With the binding built
([§ "Building"](#building)):

```sh
./gradlew --write-verification-metadata sha256 \
  :app:assembleDebug :app:testDebugUnitTest :app:assembleDebugAndroidTest \
  :wartui-core:assembleRelease :wartui-core:assembleDebugAndroidTest ktlintCheck
../crates/wartui-ffi/smoke/run.sh kotlin --write-verification-metadata sha256
```

That resolves everything CI builds, and what the previews need. The second command is for the binding's
Kotlin smoke test, a build of its own that checks against the same file and, outside AGP, resolves
some Kotlin artifacts the first does not. Run both over the committed file, never in place of it:
Gradle adds what is new and keeps the rest, and AGP's `aapt2` jar is per platform, so a Mac records
only the macOS one, and the file also holds the Linux one CI needs.

A new AGP version brings a new `aapt2`, and a Mac does not record its Linux jar, so add that by
hand. The `aapt2` component's version is the AGP version and a build number, `9.5.3-16666295`
today; give the component an `<artifact>` element for `aapt2-<agp>-<build>-linux.jar`, shaped
like the old version's, with the sha256 of the jar on Google's Maven:

```sh
v=9.5.3-16666295
maven=https://dl.google.com/dl/android/maven2/com/android/tools/build/aapt2
curl -sSfL "$maven/$v/aapt2-$v-linux.jar" | shasum -a 256
```

Run both on a cold Gradle cache, with `GRADLE_USER_HOME=$(mktemp -d)` set. A cache that
already holds the new versions, after a `--dependency-verification lenient` run say, skips the
parent POMs and BOMs it has already parsed, so the file misses them and CI, whose cache is cold,
fails on them. The same holds for removing versions nothing uses any more: list what is needed
from an empty file on a cold cache, not a warm one. An empty file loses the `aapt2` jar for the
platform you did not run on, `aapt2-<agp>-<build>-linux.jar` on a Mac, so copy that `<artifact>`
element from the old file into the new file's `aapt2` component of the same version before
committing, or add it from Google's Maven as above if the version is new.
The `aapt2` POM and `aapt2-proto`'s jar and module are the same on every platform, so the new file
already holds them.

Dependabot moves AGP, Kotlin and the Compose compiler plugin together, in one grouped pull
request. It holds JUnit's majors, since JUnit 6's tests on a device need API 35 and minSdk is 33,
and ignores MapLibre's `-globe` builds, pre-releases its version parser reads as newer than
13.8.0. Its Gradle pull requests still need the command above until
[#605](https://github.com/wowy/wartui/issues/605) automates it.
