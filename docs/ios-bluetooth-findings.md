# iOS Bluetooth pairing findings

What the pairing bench for #950 measured, and the route it settled for the iOS app.

Measured on 2026-12-31 on an iPhone 17 (iOS 27.3, build `24C69`) against device `9D:6C`, a 14-node
carrier. Runs 1 to 10 were on bridge firmware 3.1.7. The rest were on 3.1.8, which advertises the
open pairing window. The bench app was a throwaway on `spike/ios-pairing`, one screen over
AccessorySetupKit with a log. The figures come from its log and the device's `status`.

## The route

**The app finds and pairs a device in Apple's AccessorySetupKit picker.** Every pairing asked of a
device with its window open succeeded, five of five:

- The whole pairing is inside the picker: find, **Set Up**, **Done**. No second pairing request
  showed.
- No Bluetooth permission prompt showed. `CBManager.authorization` stayed `notDetermined`, and the
  central still reached `poweredOn`.
- Nothing sent the operator to Settings.

**The plain CoreBluetooth route was not measured.** It would add a permission prompt and a separate
pairing request, and the picker left no failure that needed it.

## The Info.plist

```xml
<key>NSAccessorySetupKitSupports</key>
<array><string>Bluetooth</string></array>
<key>NSAccessorySetupBluetoothServices</key>
<array>
  <string>F2410001-D870-4EB6-A5A0-ED645732A877</string>
  <string>5750</string>
</array>
```

- The bench held no Bluetooth usage string, and needed none.
- It also held `NSAccessorySetupBluetoothNames`, with `wartui `, for the runs that matched on a name.
  The route matches on no name. Whether it works with that key left out was not tried.

## What the picker matches

`ASDiscoveryDescriptor.bluetoothServiceUUID` alone finds the device. No company ID and no name is
needed.

| Match | Picker |
|---|---|
| The link service | Every wartui device, its pairing window open or closed |
| The link service and a name, `wartui ` | The device, its window open. Closed was not tried |
| `5750` (`wartui_proto::ble::PAIRING_UUID`) | Only a device with its window open |

**The app matches on `5750`.** The device lists that UUID only while its window is open:

| Window | Picker, matching on `5750` |
|---|---|
| Closed | "No Accessory Found" |
| Open | `wartui 9D:6C`, which paired |
| Open, with `wardrive esp` on | One entry for the device, which paired |

A device on firmware older than 3.1.8 never lists `5750`, so the app cannot find it.

## What the picker shows

**The app labels each device.** With `ASPickerDisplaySettings`' `filterDiscoveryResults` option, the
session gives the app each device's advertisement, and the app gives the picker an entry back. The
last two octets come from the service data under `5754`. With a match on a service alone, the
advertisement held the service data and the service UUIDs, and no local name.

- An entry shows the app's label in white, and the device's own Bluetooth name under it in gray.
- Two devices, `9D:6C` and `E6:A0`, each had a page of their own with their own name. The operator
  swipes between them.
- Without the filter every device has the one label given up front.
- The picker takes a name and an image, and no advice. Advice belongs beside FIND DEVICES.
- The search starts when the operator taps the picker's find button, not when the picker opens. By
  default it ends after 30 s.

## Timing

| Step | Time |
|---|---|
| Device found to paired, the operator's tap included | 2.9 to 11.0 s |
| Connect started to the first bytes from the device | 1.2 to 1.3 s |

The first row is runs 1, 10, 12 and 15, and the second is those and a relaunch. One more pairing,
without the filter, gave no time for the first. Its first bytes came late, while a USB `status` held
the device's host queue.

iOS ends its own link once the picker has paired (`0x13` on the device). The app's connect is a new
link that uses the bond. That link ran at MTU 247 on the 2M PHY with a 30 ms interval.

A relaunch with the window closed connected with no new pairing.

## Failures

| What happened | What the app saw | The device's bonds |
|---|---|---|
| The operator canceled | Dismissed, `ASErrorDomain` 700, no accessory | Unchanged |
| Nothing found | "No Accessory Found", then dismissed with 700 | Unchanged |
| **Set Up** with the window closed, matching on the link service | "Cannot Add Accessory", `pickerSetupFailed` with 150, then 700 | Unchanged, one `unbonded_kicks` |
| The device forgot the phone, while connected | Dropped with `CBErrorDomain` 7 | None |
| The device forgot the phone, at each later connect | Connected, then dropped 16 to 31 ms later with `CBErrorDomain` 0 | None |
| The operator forgot the device in Settings | No accessory in the session | Still holds the phone's |
| `removeAccessory` | iOS asked the operator, then `accessoryRemoved` | Still holds the phone's |

- **The picker never reported a pairing the device did not keep.** The window closed was the case
  that might have.
- **A cancel and an empty search give the app the same error.**
- **iOS does not name a bond the device lost.** Six connects of six ended with error 0, not
  `peerRemovedPairingInformation`, and the accessory still read as authorized.
- **The picker hides a device that is still in the session**, one whose bond the device lost
  included. After `removeAccessory` the picker found it and paired it.
- **`removeAccessory` appears to remove the phone's key.** The next setup paired afresh rather than
  resuming. The bench cannot read the key itself.
- **iOS asks before it removes one**, "Remove paired accessory?", and names the app and the device.
  The app needs no confirm of its own.
- **Showing the picker right after a removal failed once** with `ASErrorDomain` 550, while iOS's
  question still held the scene inactive. The app waits until its scene is active.

- **The picker can stop opening until the phone restarts.** Once, on an iPhone 17 with iOS 27.3, a
  `showPicker` right after a removal never returned and threw nothing. The next one, from a fresh
  install of the app with its scene active, did not return in over a minute either. Going to the Home
  Screen and back did not help. After a restart the same steps worked, and `showPicker` returned in
  0.1 s. The cause is not known. The app gives up after 5 s.

## What a scan returns

With no permission asked, `scanForPeripherals` returned the one device set up in the picker, with its
service data, with a service named and with none. So the app core's own survey cannot find a new
device on iOS, and the picker takes its place.

`retrievePeripherals` returned the device by the accessory's `bluetoothIdentifier`, before any scan. The identifier
stayed the same through each removal and setup, by `removeAccessory` and in Settings alike.

The central can report `poweredOff` for a few milliseconds before `poweredOn` at launch. An adapter
waits that out rather than reporting Bluetooth off.

## The adapter's rules on iOS

`crates/wartui-bridge/src/pipe.rs` holds the contract. What answers each rule on iOS:

| Rule | On iOS |
|---|---|
| `NoBond` before connecting, from `recall` and `connect` | No accessory in the session for the device |
| `pairs_on_connect` | False: only the picker pairs |
| `PairingFailed`, `PairingNotAccepted` | Never from a connect: only the picker pairs |
| `PeerForgotBond` | No error names it. Report it when a link that has just connected drops with error 0 before discovery answers, twice in a row. Once may be range |
| Pair again | `removeAccessory`, wait for the scene to be active, then the picker |
| `known` | The session's accessories. The adapter keeps each one's octets itself |

The rule of two in a row is a recommendation from the six drops above, not a measured threshold.

## The app on the phone

The Wartui app itself, measured the evening of 2026-12-31 on the same iPhone against device `9D:6C`,
on bridge firmware 3.1.8. The times come from the app's log.

| What the operator did | What the app did |
|---|---|
| Picked the device | Connected at MTU 247 in 1.1 to 1.3 s, with no second pairing |
| DISCONNECT, then tapped the device in the list | Listed it at once, and connected in 1.1 s |
| Opened the app, the device set up before | Connected by itself in 1 s |
| Opened the app with the device off, then powered it | Said `the device is not answering` after 10 s, and connected by itself once the device was up |
| Cut the device's power for 26 s during a capture | Said the connection dropped, then connected and resumed the scan. No row was lost |
| Bluetooth off in Control Center | Nothing: the link stayed up, and data kept coming |
| Bluetooth off in Settings, then on | Said `Bluetooth is off` after 1 s, and connected by itself once it was on |
| FIND DEVICES with Bluetooth off | iOS's picker said so, and offered to turn it on |
| Closed the picker with nothing picked | No error |
| Forgot the device in Settings, then opened the app | Said the phone has no pairing. TRY AGAIN showed the picker, which paired it |
| Cleared the device's pairings from a computer | Named the lost pairing after the second drop, 3.5 s from the first. A capture stayed open and lost no row |
| TRY AGAIN after that | iOS asked to remove the device. The picker then paired it in one run of two; the other is the stuck picker in § "Failures" |

## The device's screens

The app with the device's screens, tried on 2027-01-01 on the same iPhone and on an iPad mini (A20
Pro, iPadOS 27.3.1). These are what the operator saw, and no log was read.

| What the operator did | What happened |
|---|---|
| Paired and connected on the iPad | It worked as on the iPhone |
| Set up a second device, `E6:A0`, with the first still set up | The app listed both, and connected to each |
| Forgot the device in Settings with the app's list open behind it | It left the list |
| **Set Up** after the pairing window closed, the picker open throughout | iOS said "Cannot Add Accessory". It gives no reason, and the app adds no line of its own |
| FORGET ALL PAIRINGS, then TRY AGAIN with no power-cycle | iOS removed the device, and the picker paired it again |
| Started and stopped a capture with a node open | The node stayed open |
| Tapped APPLY with the device's power cut | The app said nothing was applied, and kept the change |

## Not measured

- A link lost to range while the picker pairs.
- An iOS version before 27.3.
- The app's 5 s limit against a picker that is really stuck. Only its tests cover it.
- The picker's own rename, which may stay on the phone.
