# Wartui for iPhone and iPad

Wartui, bundle `racing.deadbear.wartui`, runs a wartui device from an iPhone or an iPad. It needs
iOS or iPadOS 27 or later. The [root `README.md`](../README.md) introduces the device.

The app finds, pairs and connects a device over Bluetooth, and runs a capture over it while the app
is open ([§ "What it does not do"](#what-it-does-not-do)). A debug build also runs one over a
simulated device.

This directory is the Xcode project. The app is written in SwiftUI over the generated binding in
[`crates/wartui-ffi/swift`](../crates/wartui-ffi/README.md), and
[`docs/architecture.md`](../docs/architecture.md) goes through its folders. No release carries it,
so build it to run it.

## Building

It needs a Mac with Apple silicon, Xcode 27 and the Rust toolchain. The shaders also need Xcode's
Metal toolchain, installed once per Xcode:

```sh
xcodebuild -downloadComponent MetalToolchain
```

1. From the repository's root, build the binding. The app builds against it, and shows the version
   and the commit it was built at:

   ```sh
   crates/wartui-ffi/package/build.sh ios
   ```

2. Open `ios/Wartui.xcodeproj`, choose a simulator and run the `Wartui` scheme. From the command
   line, `NAME` is a simulator that `xcrun simctl list devices available` shows:

   ```sh
   cd ios
   xcodebuild build -project Wartui.xcodeproj -scheme Wartui \
     -destination 'platform=iOS Simulator,name=NAME'
   ```

Run step 1 again after a change to the Rust.

To run it on an iPhone or an iPad, name your developer team: copy `Config/Local.xcconfig.example` to
`Config/Local.xcconfig`, which git ignores, and set the team there. On a team that is not Dead Bear
Racing's, set a bundle identifier of your own there too (`WARTUI_BUNDLE_ID`): an identifier belongs
to the first team that signs a build with it.

## The tabs

An iPhone shows the five tabs along the bottom. An iPad shows them along the top, and they open into
a sidebar. The first line of each is a prompt that says what the device, or the scan, is doing. The
iPad app has one window, which you can resize.

A notice shows on a card under the prompt, on every tab, for 8 seconds. It says what just happened,
such as `disconnected; wartui-2026-12-08-14-22-33.db saved` after a DISCONNECT that ended a capture.
The Device tab leaves it out where its `not connected` card says the same.

| Tab | What it shows |
|---|---|
| Device | With no device, the paired devices and FIND DEVICES ([§ "Pairing a device"](#pairing-a-device)), and SIMULATE in a debug build. Once connected, the device, its nodes and its GPS receiver ([§ "Device"](#device)), and DISCONNECT, which asks first while a capture runs |
| Scan | A capture, from its START to its summary |
| Map | `No position yet` |
| Captures | `no captures yet`, and OPEN SCAN, when there are none. When there are some, no list of them |
| Settings | The app's version and commit. Above them, a line for each stored setting that could not be used, and START NEW LIST when the excluded SSIDs could not be read |

### Device

While a device is connected, the tab shows:

- **The device**: its firmware, temperature, fan, SD card and pairings.
- **The nodes**: how many are in each state, and a tile for each slot, in the color of its node's
  state. A triangle marks a node that needs a look. An outline is a slot with no node. Tap a tile to
  open its node.
- **The GPS receiver**, while one on the QWIIC port talks: its fix, the time, the altitude and the
  speed. Open `satellites` for each satellite's signal, and whether the fix uses it.
- **Faults and notes**, under the cards.

A node's card shows its status, address, firmware, the channels it scans, its temperature, its
sightings and the batches lost on the way to the device. It has a line for the supply only when that
dropped. POWER-CYCLE turns the node off for a second, and asks first. While it cannot run it is
gray, with the reason under it.

On an iPhone, and in a narrow iPad window, the node opens as a page of its own. On a wider iPad it
stands beside the device, and its tile is outlined.

The gear on the device's card opens the device's settings, in a sheet:

- **The settings**: channels, scan plan, sparse nodes, fan, WardriveESP, the SD debug log, the SD
  speed, and the GPS update rate while the device has a receiver. A change waits for APPLY, and
  DISCARD drops it. The sheet does not close until you tap one of them. A setting that cannot change
  now says why in its value's place.
- **The SD card**: its state, and FORMAT SD CARD, which asks first and erases it.
- **The pairings**: how many the device holds, and FORGET ALL PAIRINGS, which asks first. The device
  then forgets every phone and computer, this one included, and disconnects this one. Tap TRY AGAIN
  and pick the device to pair again. The button is gray while a capture runs, with the reason under
  it.

What came of an APPLY shows under the sheet's bar for 8 seconds.

The sheet closes by itself when the device goes. While only the link is down it stays open. The SD
card leaves it until the link is back, and FORGET ALL PAIRINGS is gray:

- **With nothing staged**, the settings lock too.
- **With a change staged**, it waits. APPLY says `the device is not connected, so nothing was
  applied` and keeps the change for when the link is back. DISCARD drops it.

### Scan

**Before a capture, set Auto-Lock to Never** in iOS's Settings, under Display & Brightness, and keep
the app open. With Auto-Lock on, the screen locks and iOS suspends the app, which stops the link.

| When | What it shows | Its buttons |
|---|---|---|
| Idle | Where positions come from | START WIFI, START WIFI + BT |
| Waiting for a position | What it waits for, and for how long | START WITHOUT A FIX, STOP |
| Scanning | The unique counts, Wi-Fi's in each band, the Wi-Fi channels as bars, and the nodes | STOP |
| Stopping | The same, with no clock | None |
| Summary | The capture's totals, its file and the rows written | DONE |

- **A START that cannot run is gray**, with the reason under it: `connect a device first`, or
  `no node is ready` until the device hears one. Excluded SSIDs that could not be read lock both too
  ([§ "Settings that cannot be read"](#settings-that-cannot-be-read)).
- **A `~` marks a unique count**, which is an estimate. Sightings and rows are exact.
- **The channels draw as glowing bars or as 3D boxes.** The switch on their card changes it, and the
  app remembers the choice.
- **Each small block beside the nodes line is a slot**, in the color of its node's state. An outline
  is a slot with no node.
- **STOP asks first.** A yes writes the last batch and closes the capture file.
- **Faults and notes are listed under the cards**, such as low storage.
- **The first line says `link down` and why while the device is away.** The capture stays open and
  keeps its counts. After a dropped connection it goes on once the device is back.

## Pairing a device

The device needs firmware 3.1.8 or later. An older one never shows in the search.

1. Power-cycle the device. It takes a new phone for 2 minutes.
2. On the Device tab, tap FIND DEVICES. iOS opens its own picker. Start the search there, and it
   shows the device as `wartui 96:C4`, its last two octets. Swipe between devices when it finds
   several.
3. Set the device up in the picker. That pairs it, with no second request, and the app connects as
   the picker closes.

The app asks for no Bluetooth permission: the picker gives it the devices you set up, and no other.

After that, the app connects to the device last used by itself when it opens, and keeps trying while
that one is away. To use another, tap CANCEL, or DISCONNECT once connected. The Device tab then lists
each device already set up under `paired devices`, with the last one marked `last used`: tap one to
connect it. FIND DEVICES is for a device not set up yet, and iOS's picker hides the others.

**A device that does not show is outside its 2 minutes, or connected to something else.** It takes
one Bluetooth connection at a time. Power-cycle it, then tap FIND DEVICES again.

**`Cannot Add Accessory` in iOS's picker usually means the 2 minutes ran out** while the picker was
open. Tap Done, power-cycle the device, then tap FIND DEVICES again.

When a connection fails, the `not connected` card says why, and has TRY AGAIN where that helps:

| The card says | What to do |
|---|---|
| `the device forgot this iPhone`, or `iPad` | Power-cycle the device and tap TRY AGAIN within 2 minutes. After FORGET ALL PAIRINGS, TRY AGAIN alone is enough. iOS asks to remove the device first, then the picker finds it again. |
| `Bluetooth is off` | Turn Bluetooth on in iOS's Settings. The app then connects by itself. |
| `the search for devices failed` | Try again. If it fails again, restart the phone: iOS's picker can stop opening until then. |
| `the device is not answering` | Power the device and come closer, or disconnect the phone or computer using it. The app keeps trying by itself. |

To remove a device from the phone, forget it in iOS's Settings. TRY AGAIN or FIND DEVICES sets it up
again, within 2 minutes of a power-cycle.

## Settings that cannot be read

One setting that cannot be used costs that setting alone. The app goes back to its default, and the
Settings tab says so until the next launch. A lost API key's line stays until a new key is set.

The excluded SSIDs are the exception, since an empty list would record the networks you excluded.
When they cannot be read, no scan starts. START NEW LIST on the Settings tab asks first, then saves
an empty list, and the scans start again.

## The simulated device

A debug build's Device tab has SIMULATE while there is no device. It starts a full carrier of 14
simulated nodes, which report made-up networks. A capture over it is a real capture file, kept
beside the others. A release build has no SIMULATE.

A simulated capture has no source of positions, so it starts at once and does not wait for a fix.

## Launch arguments

A debug build takes two, in the scheme's arguments in Xcode, or after the bundle identifier in
`xcrun simctl launch`. A release build ignores both.

| Argument | What it opens |
|---|---|
| `-WartuiFixture NAME` | One screen over sample data, with no app core and no stored settings, such as `device-connected`, `device-sky`, `device-node` or `device-settings`. `Wartui/Gallery/Fixture.swift` lists the names |
| `-WartuiStore scratch` | The app itself, over new settings, captures and API keys of that launch's own, apart from the ones it keeps. It has no radio: FIND DEVICES says `Bluetooth is not available to the app` |

```sh
xcrun simctl launch booted racing.deadbear.wartui -WartuiStore scratch
```

## Where its files live

| What | Where | In the phone's backups |
|---|---|---|
| Captures | Application Support | Yes: a capture cannot be made again |
| Settings, and the last two octets of each device set up | The app's preferences (`UserDefaults`) | Yes |
| Territories and firmware images | `Library/Caches` | No: both can be downloaded again |
| A share's and an upload's files | The temporary directory | No |
| API keys | The Keychain | They never move to another iPhone or iPad |

iOS empties `Library/Caches` when storage is very low.

## What it does not do

- Connect a device over a cable. iOS gives an app no USB serial device.
- Keep the link with the screen off or the app in the background, where iOS suspends the app
  ([§ "Scan"](#scan)).
- Keep the screen on by itself during a capture.
- Use the phone's location, so no sighting it records has a position from the phone.
- Draw the map.
- List, share, save, upload or delete captures.
- Change one of the app's own settings or enter an API key. Starting a new excluded list is the one
  exception. The device's settings are on the Device tab ([§ "Device"](#device)).
- Update the device or its nodes.

## Tests and previews

```sh
cd ios
xcodebuild test -project Wartui.xcodeproj -scheme Wartui \
  -destination 'platform=iOS Simulator,name=NAME'
```

That runs the unit tests and the UI tests. These UI tests run over a scratch store, all but the last
with the simulated device:

- a whole capture by touch
- a DISCONNECT that asks first while a capture runs
- a DISCONNECT after which the tab bar leaves the first line clear
- a POWER-CYCLE of the open node
- a FORGET ALL PAIRINGS that the device carries out
- the device's settings: a change dropped by DISCARD, and both questions answered no
- the device's settings: an APPLY that says what it did with the sheet scrolled down
- an unreadable excluded list, until a new one is started

They pass on an iPhone in portrait, and on an iPad in portrait and in landscape. CI runs them on an
iPhone alone, so run them on an iPad too after a change to a layout.

`tools/ios/previews.sh OUT_DIR [FIXTURE...]` draws each fixture, or those named, as a PNG at three
widths, on simulators it creates. [`.claude/rules/swift.md`](../.claude/rules/swift.md) holds the
Swift standards.
