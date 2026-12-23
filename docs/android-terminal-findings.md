# The terminal app on a phone — bench on 9D:6C

Measured on 2026-12-02 on 9D:6C, a carrier-14 bridge with its fourteen nodes on a desk, from a
Pixel 8 on Android 17 (API 37, 4 KB pages). The bridge ran firmware 1.1.0, its radio 0.1.0 and
the nodes 0.7.1. The phone ran `wartui-terminal`, the terminal app this repository carried until
#512 removed it: the `wartui` binary on a terminal widget, reaching USB and Bluetooth through the app over a
socket. The bridge's CH343 was on the phone's port throughout, and the board had its own power.

The binary was built at `ff03aefb`. The bench found two faults in the app, and the app was
rebuilt with each fix and run again the same day: `85502ba8` and `29d99bb0`. The Rust side did
not change. A review after the bench found a third, in both halves, which no check here had
reached: a `run` that lost the cable. It was fixed in `8b36bd53`, and that one check was run on
a build at `a104637e`.

A Mac read the phone over wireless debugging: the app's log lines, Android's own Bluetooth
record (`dumpsys bluetooth_manager`), and the captures from the app's external files directory.
Every figure below is from one of those, or from the bridge's status replies in a capture. Where
it is the operator's word alone, the text says so.

The earlier Bluetooth benches are
[`ble-host-link-findings.md`](ble-host-link-findings.md), whose § "The phones" ran a Pixel 8
with nRF Connect, and [`c6-ble-pairing-findings.md`](c6-ble-pairing-findings.md).

## Results

| Check | Result |
| --- | --- |
| `wartui ports`, first start, bridge attached | Failed: the USB dialog was behind the app. Fixed, then listed the CH343 |
| A replug | No second dialog. The next command had the device |
| `wartui status` twice, `wartui sniff` and an unplug, over USB | As expected, by the operator's report |
| `wartui run --gps bridge` over USB, 46 s | 14 nodes, 0 batches lost, peak host lag 4 ms |
| The cable out and in again during a `run` over USB | The run had the bridge again 6.1 s after the unplug |
| `wartui bluetooth pair`, then `wartui status --link bluetooth` | Paired and bonded on the first try. One pairing, none failed |
| `wartui run --link bluetooth`, 3 min 44 s | 14 nodes, 0 batches lost, 0 dropped writes, peak host lag 251 ms |
| The same for 11 min 43 s, the screen off for 10 min 33 s of it | 0 batches lost, no disconnect, peak host lag 273 ms |
| Four reconnects with the bond held | Subscribed 0.56 to 0.58 s after connecting, with no prompt |
| `wartui bluetooth forget`, then a command over Bluetooth | Failed with no cause named. Fixed: the error names the bond and the fix |
| Forget the bridge on the phone, pair again | Paired and bonded on the first try |

## USB

- **Android asked once all day.** The operator allowed the dialog at the start. The grant then
  held through an unplug and a replug 4.5 s apart, after which a `run` had the device 27 s
  later with no dialog, and through four installs over the app. `dumpsys usb` listed no grant
  at any point, so it is no way to read one.
- **A refusal was not run**, so nothing here says how long one holds. The app treats it as
  holding until the next plug.
- **Another app is offered the bridge at each plug.** The phone has an app whose manifest names
  the CH343, and Android opened its own `Open … to handle USB Single Serial?` 0.1 s after the
  replug. The operator dismissed it. `wartui-terminal` names no device in its manifest, and
  Android offers it nothing.
- **The dialog was lost on the first start.** The app asked for the USB device and for Nearby
  devices in the same instant. Android opens its USB dialog in a task of its own, and the
  Bluetooth prompt opened in the app's task 11 ms later, in front of it. Allowing Bluetooth
  returned to the terminal with the USB dialog alive behind the app and out of reach. Every
  command then said `Android is asking to let wartui use the bridge` with nothing on screen. A
  replug recovers it. The app now keeps the USB dialog back until the Bluetooth prompt is
  answered (`85502ba8`). On the next first start Android opened the prompt, and the USB dialog
  5.0 s later, as the operator allowed the first.
- **The same loss remains when the operator leaves the app with the dialog up.** The dialog's
  task does not come back with the app. The manual says to plug the bridge in again.
- **A run over USB lost nothing.** 46 s, fourteen nodes joined, 10 or 11 heartbeats from each,
  95 observations, no batch gap, no garbled or undecodable frame. The host's lag peaked at 4 ms
  and its slowest store commit took 9 ms, on the phone's shared storage. `wartui export` wrote
  the CSV beside the capture.
- **A run finds the bridge again after a replug.** The binary kept the descriptor Android
  granted for as long as it ran, and a device plugged in again is another to Android, so by a
  review's reading a `run` that lost the cable stayed disconnected until it was quit. The bench
  had not tried it. The app now ends the granted connection when Android reports the device
  detached, and the binary asks again at that end (`8b36bd53`). With that, the app let the
  device go 3.5 s after the bridge's last status reply, and the next reply arrived 6.1 s later,
  the cable's time out included. The next round of heartbeats had all fourteen nodes. The
  bridge kept its own power, and its uptime counted through. By the operator's report Android
  asked nothing for wartui at the replug, and offered the bridge to the other app as before.
- **`status` twice and `sniff` through an unplug** went as on a desktop, by the operator's
  report: the uptime counted on between the two, and `sniff` reported the link down when the
  cable came out. No log was kept of either.

## Pairing

`wartui bluetooth pair` opened the bridge's window over USB, and `wartui status --link
bluetooth` connected inside it.

| Step | After the connection |
| --- | --- |
| MTU settled, at 182 | 0.25 s |
| Services read | 1.15 s |
| Encrypted, once the operator accepted Android's request | 7.25 s |
| Subscription answered, GATT status 0 | 7.43 s |

- **Android holds the subscription's write through the pairing.** The driver wrote the
  descriptor before any bond existed. Android raised its pairing request, and answered the write
  with status 0 once the link was encrypted, 6.3 s after it was written. No status 5 or 15
  reached the app, so nothing retried. The operator's answer is most of that time: the second
  pairing of the day took 4.3 s.
- **It fits the bridge's deadline with room.** The C6 gives a central inside the window 30 s
  ([`PAIR_WITHIN`](../crates/wartui-bridge/src/ble.rs)).
- **The bridge counted one pairing and none failed**, no unbonded kick, and two bonds after it:
  the phone's and the one it held before.

## The link

- **MTU 182, 1M PHY, a 45 ms interval**, encrypted and bonded in every status reply. 182 is
  what the C6 serves
  ([`ble-host-link-findings.md`](ble-host-link-findings.md#the-c6-serves-an-att-mtu-of-182)). The
  driver asks Android for 517 and for no PHY or connection priority, so the PHY and the interval
  are Android's defaults. nRF Connect on this phone ran 2M in November.
- **A bonded reconnect subscribes in under 0.6 s.** Four of them: 0.57, 0.57, 0.58 and 0.56 s
  from the connection to the subscription's answer, each at MTU 182, none with a prompt.
- **A remembered bridge is connected without a scan.** The first run searched for 2.0 s. Each
  run after it asked to connect 6 to 14 ms after the process started, and was subscribed 0.85
  to 0.90 s later.
- **3 min 44 s of `run` lost nothing.** Fourteen nodes joined within 0.5 s of the subscription,
  45 heartbeats from each, 146 observations, no batch gap, no duplicate, no garbled or
  undecodable frame. The bridge counted 0 dropped writes and 0 resynced bytes. The log holds no
  warning.
- **The host's lag peaks near a quarter second over Bluetooth**, against 4 ms over USB: 251 ms
  in that run and 273 ms in the long one, with an average of 60 ms across the long one's 142
  status periods. The store dropped nothing behind it. No run measured where the time goes.
- **A clean close ends the link with status 0.** The driver turns notifications off, Android
  confirms the write, and the disconnect follows 9 to 19 ms later.

## The screen off

A `run` of 11 min 43 s, on one connection, with the screen off from 59 s in until 11 s before
the end: 10 min 33 s.

| | Screen on, first 59 s | Screen off | Screen on, last 11 s |
| --- | --- | --- | --- |
| Average host lag | 74 ms | 58 ms | 89 ms |
| Peak host lag | 273 ms | 229 ms | 139 ms |

- **Nothing was lost and nothing slowed.** 141 or 142 heartbeats from each node, never more
  than 5.7 s apart on a 5 s period. No batch gap, no dropped write, the interval still 45 ms.
- **The app has no foreground service**, and Android let the process and its link run for those
  ten minutes all the same.
- **It is not a pocket.** The phone had wireless debugging on and a USB device attached, either
  of which may keep it more awake, and ten minutes does not reach Android's deep doze.

## A bridge that forgot the phone

`wartui bluetooth forget` cleared the bridge's bonds, and the phone kept its own. The command
went over Bluetooth, the link `wartui.toml` remembered from the runs. The bridge cleared the
bonds and ended that link itself.

A command over Bluetooth then failed after four tries in 15 s, each try the same:

| What Android did | When |
| --- | --- |
| Connected | 0 |
| Tried to encrypt with its bond, and failed with status 5 | 0.26 s |
| Ended the link itself, with the controller's reason 5 | 0.27 s |

The app heard of it in three places, inside 20 ms and in no fixed order:

- **The MTU request failed with GATT status 133.**
- **The link ended with GATT status 257.** Android 17 gives 257 for this end and for a link the
  bridge ended with reason `0x13`, so the status names neither. Only a close the app asked for
  differs, at 0.
- **An `ACTION_ENCRYPTION_CHANGE` broadcast said the encryption failed, with status 5.** Over
  twelve tries it arrived from 16 ms before the link's end to 5 ms after it.

**Android sent no `ACTION_KEY_MISSING`**, the broadcast Android 16 added for a peer that holds
no bond. Its history of broadcasts held none after the first four tries, and the app's receiver
heard none in the sixteen after them.

At `ff03aefb` the driver listened only for that one, through a receiver registered as not
exported. Android's documentation says such a receiver gets nothing from the Bluetooth stack,
whose process is not the system's. The bench did not test that, since the receiver that heard
the encryption change is exported. So the driver knew nothing of the bond, answered the connect
as made when the MTU request failed, and left the next request to fail by the race. The
operator read one of three errors, by turn: `the link ended: GATT status 257`, `no link … is up`
and `Android would not start service discovery`.

The driver at `29d99bb0`:

- **hears both broadcasts through an exported receiver**, and takes a failed encryption change
  against a bond the phone holds as the peer having forgotten it;
- **waits 0.5 s for that word** when a bonded peer's link ends without a cause, and ends the
  wait when the word comes;
- **holds a connect whose MTU request failed for 0.5 s**, so a link that is ending fails the
  connect and is never reported as made;
- **fails a request that arrives after a drop with the drop's error.**

The same command then failed its connect on every try with one error, which carries the fix as
the errors for Bluetooth off and not allowed do: `could not connect to 9D:6C: the bridge holds
no bond for this phone: remove the bridge in Android's Bluetooth settings, then pair again
inside the bridge's pairing window`. The operator did that, and the phone paired on the first
try.

An app has no call to remove a bond, so the operator's trip to Settings stays.

## A phone that forgot the bridge

A bench on 2026-12-08, with the Wartui app on the same phone and 9D:6C. The operator removed the
bridge in Android's Bluetooth settings while the app ran. The bridge advertises its link from a
random static address, and `dumpsys bluetooth_manager` showed what followed:

| What Android did | Address type it connected to |
| --- | --- |
| Every connection before the removal | `random` |
| `Remove bond … Device removed` | (its record of the device deleted) |
| Every connection after it | `public`, which nothing answers |

- **No connection formed, so no pairing prompt appeared**, and the library retried without end.
  A device built from the address alone, as the stack built it, takes a public address once
  Android holds no record.
- **Android kept the device's type, LE, after the removal**, but not its address type. The stack
  counted a device with a known type as reachable without a scan, so it never scanned again.
- **A fresh process that scanned first connected to `random`**, Android showed its pairing
  request, and the phone bonded.

The stack builds each device with `getRemoteLeDevice` and the random address type, so a connect
reaches the device whether or not Android holds a record of it. A device this phone holds no bond
for is still scanned for first, so a run takes a bonded device that advertises.

## A phone outside the pairing window

A bench on 2026-12-15, with the Wartui app on a Galaxy S20 FE on Android 13 (API 33) and D0:1C.
The phone held no bond for the bridge: the operator had removed it in Android's Bluetooth
settings. The app was CI's build of #722, first at `751bd612` and then at `c2304af5`. The bench
of #537 met the first case on a Pixel 8 on Android 17 and E6:A0, where the end came as GATT
status 257 and the Device tab showed it raw.

**The window closed, and TRY AGAIN.** Seven tries, each alike:

| Step | When |
| --- | --- |
| Connected, MTU settled at 247, services read | 0 to 0.88 s |
| Subscription asked, and Android began its pairing (`SMP_Pair`) | 25 ms later |
| The bridge ended the link, controller reason `0x13` | 23 to 35 ms after the pairing began |
| `onConnectionStateChange`, status 0 | 12 ms later |

- **Android's bond state never left none.** Its pairing failed before it reached bonding, so no
  `ACTION_BOND_STATE_CHANGED` was sent and no pairing request appeared. Android's own record
  named the failure `SMP_CONN_TOUT`.
- **The end came as status 0**, with the subscription unanswered. `onDescriptorWrite` never came.
- **At `751bd612` the Device tab said** `could not subscribe to D0:1C: the link ended: this phone
  asked for it (GATT status 0)`. That build named a failed pairing only from a bond state that
  fell from bonding to none, and worded status 0 as the app's own close.
- **At `c2304af5` it said** `the device may have refused this phone`. That build reads the end of
  an unbonded link, while its subscription waits for an answer, as a failed pairing.
- **The library retried 2.5 to 15 s apart**, and each try paired again.

**The window open, and the request declined.** The operator power-cycled the bridge and tapped
Cancel on Android's pairing request:

| Step | When |
| --- | --- |
| Connected | 0 s |
| Android began its pairing | 0.87 s |
| Bond state none to bonding, and the request shown | 1.16 s |
| Cancel tapped; bond state bonding to none, unbond reason 9 | 3.6 s |
| The bridge ended the link, controller reason `0x13`; status 0 | 29.8 s |

- **The link stayed up for 26 s after the Cancel**, and Android never answered the
  subscription. The Device tab said `accept the pairing request on this phone` until the bridge's
  30 s deadline ended the link.
- **Unbond reason 9 is Android's fallback**, so the number says nothing of who ended the pairing.
- **The shape tells the two cases apart.** A bridge outside its window ends the link while the
  bond state is still none. A declined request moves the bond state to bonding and back, and
  the link stays up.
- **The first try after the power-cycle was ended as the closed window's are**, 25 ms after its
  pairing began and 1 s after the bridge first answered a connection. The next try, 16 s later,
  got the request. Why the first was ended was not looked into.

**The window open, and the request accepted.** The library's next try came 10.5 s after that
end, inside the same window:

| Step | When |
| --- | --- |
| Connected | 0 s |
| Bond state none to bonding, and the request shown | 1.14 s |
| Accept tapped | 12.5 s |
| Bonded | 13.4 s |
| Subscription answered, GATT status 0 | 13.5 s |

**The bridge switched off under a bonded phone.** The controller named a supervision timeout,
`0x08`. A write in flight failed with status 133, and the end came as status 0, 13 ms later. Each
connect after it ended with status 133, 6 to 16 s apart, and the Device tab said `could not
connect to D0:1C: the link ended: the stack's general error (GATT status 133)`. Neither
refusal line showed.

- **Android 13 gave status 0 for every end**: the bridge's own and a timeout alike. So on this
  phone no end is named a timeout, and a link lost to range as an unbonded phone subscribes
  reads as a failed pairing too.

## A pairing request not accepted

A bench on 2026-12-23 for #726, with the Wartui app on a Pixel 8 on Android 17 (API 37, build
`CP4A.261205.008.B2`) and E6:A0. The app was a debug build of `c120d343`. The phone held no bond
for the bridge in any run. The operator reported what the Device tab showed, and the times are
from the phone's log.

**Declined**, inside the pairing window:

| Step | When |
| --- | --- |
| Connected | 0 s |
| Bond state none to bonding, and the request shown | 0.99 s |
| Cancel tapped | 5.69 s |
| Bond state bonding to none, unbond reason 1 | 5.71 s |
| The subscription failed as not accepted, and the app closed the link | 6.24 s |

- **The Device tab said** `the pairing request was not accepted` 0.55 s after the Cancel. The app
  made no other connect in the 39 s before the operator opened it again.
- **Android never answered the subscription**, and the link stayed up, as on Android 13.
- **The unbond reason was 1**, where Android 13 gave 9.

**Left unanswered**, inside the pairing window:

| Step | When |
| --- | --- |
| Connected | 0 s |
| Bond state none to bonding, and the request shown | 1.36 s |
| The app announced the wait | 3.69 s |
| The bridge ended the link; status 257 | 30.04 s |
| Bond state bonding to none, unbond reason 1 | 30.17 s |

- **The Device tab said the same line**, and the app made no other connect.
- **The bond state fell 127 ms after the link's end**, by the order the app heard them.

**The window closed.** Five tries, each alike:

- The bridge ended the link 51 to 53 ms after Android began its pairing, and the end came as
  status 257, 0.8 s after the connection.
- **The app heard no bond state change.** Android's own record has a change from none to none, with
  `SMP_CONN_TOUT`, which it does not send to an app. So the shape is Android 13's.
- The Device tab said `the device may have refused this phone`, and the app connected again 10.4,
  20.5, 40.3 and 60.4 s after each end: the refusal's doubling wait, up to its 60 s ceiling.

**The adapter's 500 ms wait met no case that needs it.** It waits after the bond falls to none for
a link's end that would make the fall a refusal. Neither phone has shown a fall before an end.

**Not run:** a decline and an unanswered request in this build on Android 13.

## Every GATT status seen

| Status | Where | Meaning here |
| --- | --- | --- |
| 0 | Every connection, MTU, discovery and descriptor write of a working link | Success |
| 0 | The end of a link the app closed | This phone asked for it |
| 133 | The MTU request, up to 14 ms before the end of a link Android was ending | The stack's general error |
| 257 | The end of a link the bridge ended, and of one Android's security ended | No reason given |
| 0 | On Android 13, the end of a link the bridge ended, and of one that timed out | No reason given |
| 133 | On Android 13, a write in flight as a link timed out, and a connect to a bridge that is off | The stack's general error |

Android's own record names the controller's reason for each end: `0x16` for the app's close,
`0x13` for the bridge's, `0x05` for the failed encryption. None of the three reaches
`onConnectionStateChange`.

## The page-size dialog

Android shows `Android App Compatibility` at each start of the app, on a phone with 4 KB pages,
because the build is debuggable. The operator dismissed it each time. It names two libraries:

- **`libtermux.so`: `LOAD segment not aligned`.** The library is Termux's, as published, and is
  4 KB-aligned. The dialog is the whole cost on this phone.
- **`libwartui.so`: `Unknown error`.** It is the `wartui` executable under a library's name,
  so that Android unpacks it. Its segments are 16 KB-aligned, which the build checks.

## Size

The APK is 13.4 MB (13,430,074 bytes) for arm64, debug-built. `libwartui.so` is 10.3 MB in it
(10,318,096 bytes, stripped) and 5.2 MB compressed. That binary links `wartui-ffi`, which the
desktop binary does not. The binary of the app's first cut, with no socket in it and no
`wartui-ffi`, is 9,935,656 bytes, so the two links to the app cost 382 KB.

## What this settles

- **The app does what Termux does over USB**, with one dialog and no `termux-usb`.
- **The socket carries the radio.** The link driver in `wartui-bridge` ran unchanged over
  records to the app, through pairing, four reconnects and a quarter hour of capture, and lost
  nothing.
- **`GattDriver` keeps the adapter contract on a real phone**, and Android 17's way of
  reporting a forgotten bond is in it and in its tests.
- **Android pairs inside the subscription**, as `pairs_on_connect` says of it, with no retry
  from the driver.

## What this does not settle

- **A phone in a pocket.** No run was made with wireless debugging off, the port empty and the
  phone still for longer than ten minutes.
- **A link lost to range, or to a bridge reset.** Every link here ended at a close or at the
  bridge's own disconnect.
- **A scan with the screen off.** Each search started with the screen on.
- **A forgotten bond on Android 13 to 15.** Neither broadcast exists there. Such a phone reads
  the link's end with no cause, as this one did before the fix. CI's emulator at API 33 has no
  bridge to forget it.
- **Whether a missing key always fails with status 5.** The driver takes any failed encryption
  against a held bond as the bond forgotten, and one bridge on one phone showed one status.
- **A refused USB dialog, and a second bridge.** Neither was run.
- **A scan Android refuses.** Android limits an app to five scan starts in 30 seconds, and the
  driver reports a scan refused after Android took the call. No scan here was refused, so
  nothing shows how Android 17 says it.
- **Throughput.** A real fleet on a desk sends under 3 KB/s. No load ran, and 2M PHY and a
  shorter interval were not asked for.
- **`ota` and `flash-bridge` from the app**, over either link.
