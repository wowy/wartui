# wartui-pager

wartui on Hak5's WiFi Pineapple Pager: the fleet drawn on the Pager's 480×222 screen with
[`pagerctl`](https://crates.io/crates/pagerctl), and steered with its buttons. It runs the same
capture as the terminal view, from `wartui_app::view::View`.

It reaches the bridge over USB, on the Pager's USB-A port, or runs the simulator. It uploads
captures to WDGWars and WiGLE and exports them as WiGLE CSVs.

## Running it

```sh
wartui-pager                                # the bridge over USB
wartui-pager --sim 14                       # 0 to 14 simulated nodes instead
wartui-pager --config PATH                  # wartui.toml, as `wartui --config` reads it
wartui-pager --log-file PATH                # the only way to see transport logs on the device
```

Every capture goes in `/root/loot/wartui`, the simulator's included, named as `wartui run` names
one. Over SSH, leave `PAGERCTL_EXTERNAL_TAKEOVER` unset so the binary takes the screen itself.

Start capture waits on Connecting until the bridge announces itself, showing each reason the
link gives. With no bridge attached, it says to check the cable goes to the board's DATA port.
No capture file exists until then. For a bridge on another firmware, Connecting shows the fix
(update it with `flash-bridge` on a desktop) and keeps waiting, and B goes Home. A capture file
that cannot be created shows Capture not started.

| Screen | D-pad | A | B |
|---|---|---|---|
| Home | move | pick: Start capture, Captures or Exit | nothing |
| Connecting | nothing | nothing | Home |
| Capture not started | nothing | nothing | Home |
| Fleet | move between nodes | open the node | capture menu |
| Fleet, waiting for a GPS fix | nothing | start without a fix | capture menu |
| Node | up and down: the previous or next node | power-cycle it, after a confirm | fleet |
| Capture menu | move | pick: GPS, Settings, Upload this capture, Faults and notes, Stop capture | fleet |
| GPS | nothing | nothing | capture menu |
| Settings | up and down: row; left and right: change | apply and save | capture menu, nothing applied |
| Faults and notes | up and down: scroll | nothing | capture menu |
| Stop confirm | nothing | stop | capture menu |
| Summary | nothing | Captures | Home |
| Captures | move | row 1: upload every capture's new rows; else the capture's actions | Home |
| Capture actions | move | Upload or Export | Captures, on the same row |
| Upload, preparing | up and down: scroll | nothing | cancel, back |
| Upload, confirm | up and down: scroll | send | cancel, back, saying `not uploaded` |
| Upload, sending | up and down: scroll | nothing | back; the upload carries on |
| Upload, ended | up and down: scroll | back | back |
| Exporting | nothing | nothing | nothing |
| Exported | up and down: scroll | Captures, on the same row | Captures, on the same row |

The settings are the terminal's settings modal, less the API keys and excluded SSIDs, which are
kept as the file has them. A row with nothing to change says why, in the terminal's words. Each
press that does something says so on the bottom line for 10 s. The Summary gives the capture's
file name, the rows written and dropped, and any port that has not closed.

POWER is the firmware's. A stop signal stops the capture as Stop capture does, and exits. The
process exits non-zero when a capture does not stop cleanly.

## Uploading and exporting

Captures is on Home, and on the Summary's A. Its first row uploads every capture's new rows; any
other row opens that capture's actions, Upload and Export. The capture menu's Upload this capture
sends the running capture.

The keys are read from the config file (`--config`) at each upload, so a change takes effect on
the next one. They are not edited on the Pager. Put them under `[api-keys]`: `wdgwars`, and
`wigle-name` with `wigle-token`. A site with no key is left out, and with none the page says where
to add them, naming the file read: `--config`'s, else the default `wartui.toml`.

An upload asks once, on a confirm that shows what each site would take, and sends on A. "Upload all
new" asks once for every capture. Nothing is sent before A. B on the confirm drops the upload,
and B while it sends leaves it running. One that ends with its page closed says so on a notice:
`upload finished`, or `upload: WiGLE failed`. On Captures, a notice stays until A or B. Stopping a capture drops an upload still preparing or
asking. A `--sim` capture holds test data and is never uploaded.

An export's and an upload's temporary files go in `/root/loot/wartui`, on the eMMC, not in the
Pager's RAM-backed `/tmp`. A `SQLITE_TMPDIR` set in the payload's environment overrides it.
`crates/wartui/README.md` § "Uploading" has each site's rules and what its replies mean.

Export writes the capture's WiGLE CSV beside it, leaving out the excluded SSIDs, and shows its
path to copy off with `scp`. It refuses to write over a CSV that is there: `already exported`.

## Hak5's `pineapd`

`pineapd` reads a GPS on the USB-A port by default, and takes a share of the bridge's stream. A
USB capture turns its GPS off (`uci set pineapd.@pineapd[0].pineapgps=0`) and restarts it before
the link opens, and sets the value it read back and restarts it again when the capture ends. The
change is never committed, so a reboot restores it after a `SIGKILL`. If `pineapd`'s GPS is
still off after the app (`uci get pineapd.@pineapd[0].pineapgps` reads `0`),
`uci set pineapd.@pineapd[0].pineapgps=1`, `uci commit pineapd` and `/etc/init.d/pineapd restart`
turn it back on.

## The LED and the motor

| LED | When |
|---|---|
| green | the link is up and every node is fine |
| yellow | a node needs attention, or there is no node |
| red | a node is at fault |
| red, slow blink | the link is down |

The Pager vibrates once when the link drops. At each capture's end and at exit it sends
`LED FINISH`, except on a stop signal: the payload hands the LED back itself, since the `LED`
command takes about 0.4 s of the second the firmware allows.

## Seeing the screens

```sh
cargo run -p wartui-pager --example render -- OUT_DIR
```

It writes a PNG per screen, drawn from the test fixtures on pagerctl's fake backend.

## The font

JetBrains Mono Bold, under the SIL Open Font License 1.1 (`fonts/OFL.txt`), embedded as a
pagerctl atlas. `tools/pager/fonts.sh` downloads the pinned release, checks it and builds the
atlas, which is committed, so a build needs neither the script nor FreeType.
