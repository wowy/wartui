# Wartui for iPhone and iPad

Wartui, bundle `racing.deadbear.wartui`, runs a wartui device from an iPhone or an iPad. It needs
iOS or iPadOS 27 or later. The [root `README.md`](../README.md) introduces the device.

The app runs a capture over a simulated device, in a debug build. It finds no real device
([§ "What it does not do"](#what-it-does-not-do)).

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
a sidebar. The first line of each is a prompt that says what the device, or the scan, is doing.

| Tab | What it shows |
|---|---|
| Device | The device: its name, firmware, temperature, fan, SD card and pairings. With none, the prompt alone, and SIMULATE in a debug build |
| Scan | A capture, from its START to its summary |
| Map | `No position yet` |
| Captures | `no captures yet`, and OPEN SCAN, when there are none. When there are some, no list of them |
| Settings | The app's version and commit. Above them, a line for each stored setting that could not be used, and START NEW LIST when the excluded SSIDs could not be read |

### Scan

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
| `-WartuiFixture NAME` | One screen over sample data, with no app core and no stored settings. `Wartui/Gallery/Fixture.swift` lists the names |
| `-WartuiStore scratch` | The app itself, over new settings, captures and API keys of that launch's own, apart from the ones it keeps |

```sh
xcrun simctl launch booted racing.deadbear.wartui -WartuiStore scratch
```

## Where its files live

| What | Where | In the phone's backups |
|---|---|---|
| Captures | Application Support | Yes: a capture cannot be made again |
| Settings | The app's preferences (`UserDefaults`) | Yes |
| Territories and firmware images | `Library/Caches` | No: both can be downloaded again |
| A share's and an upload's files | The temporary directory | No |
| API keys | The Keychain | They never move to another iPhone or iPad |

iOS empties `Library/Caches` when storage is very low.

## What it does not do

- Find, pair or connect a device, over Bluetooth or a cable.
- Use the phone's location, so no sighting it records has a position from the phone.
- Draw the map.
- List, share, save, upload or delete captures.
- Change a setting or enter an API key. Starting a new excluded list is the one exception.
- Update the device or its nodes.

## Tests and previews

```sh
cd ios
xcodebuild test -project Wartui.xcodeproj -scheme Wartui \
  -destination 'platform=iOS Simulator,name=NAME'
```

That runs the unit tests and the UI tests. Two UI tests run over a scratch store: a whole simulated
capture by touch, and an unreadable excluded list until a new one is started.

`tools/ios/previews.sh OUT_DIR` draws each fixture as a PNG at three widths, on simulators it
creates. [`.claude/rules/swift.md`](../.claude/rules/swift.md) holds the Swift standards.
