# wartui-pager

wartui on Hak5's WiFi Pineapple Pager: the fleet drawn on the Pager's 480×222 screen with
[`pagerctl`](https://crates.io/crates/pagerctl), and steered with its buttons. It runs the same
capture as the terminal view, from `wartui_app::view::View`.

It runs against the simulator only: it has no USB link, settings, power-cycling, upload or
export yet.

## Running it

```sh
wartui-pager --sim 14                       # 0 to 14 simulated nodes; required for now
wartui-pager --sim 14 --config PATH         # wartui.toml, as `wartui --config` reads it
wartui-pager --sim 14 --log-file PATH       # the only way to see transport logs on the device
```

The capture goes in the working directory, named as `wartui run` names one. Over SSH, leave
`PAGERCTL_EXTERNAL_TAKEOVER` unset so the binary takes the screen itself.

| Screen | D-pad | A | B |
|---|---|---|---|
| Home | move | pick: Start capture or Exit | nothing |
| Fleet | move between nodes | open the node | capture menu |
| Node | up and down: the previous or next node | nothing | fleet |
| Capture menu | move | pick: GPS, Faults and notes, Stop capture | fleet |
| GPS | nothing | nothing | capture menu |
| Faults and notes | up and down: scroll | nothing | capture menu |

POWER is the firmware's. A stop signal stops the capture as Stop capture does. The process
exits non-zero when the capture does not stop cleanly.

## Seeing the screens

```sh
cargo run -p wartui-pager --example render -- OUT_DIR
```

It writes a PNG per screen, drawn from the test fixtures on pagerctl's fake backend.

## The font

JetBrains Mono Bold, under the SIL Open Font License 1.1 (`fonts/OFL.txt`), embedded as a
pagerctl atlas. `tools/pager/fonts.sh` downloads the pinned release, checks it and builds the
atlas, which is committed, so a build needs neither the script nor FreeType.
