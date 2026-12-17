#!/usr/bin/env python3
"""Print what the running view drew, as text.

The tests in `crates/wartui/src/tui/` render widgets through ratatui's `TestBackend`:
a `Snapshot` built by hand, one frame drawn, assertions against the text. That is
the regression net and it stays the first thing to reach for. It also never runs
the event loop, never runs `ratatui::try_init()`, and never sees the simulator, so
nothing in the repository covers what the binary actually puts on a screen. The one
record of that is `docs/images/wartui-example.png`, which a person can read and a
diff cannot.

This closes that gap with pyte, a VT100 emulator with no terminal behind it. The
binary runs on a pty — `try_init()` refuses anything that is not a tty, and the
pty is also what fixes the width, which decides which layout the view chooses —
and everything it draws is fed to a `pyte.Screen`. What comes back is the grid:

    tools/render.py --sim 3 --cols 120 --rows 30

`--keys` presses keys before the capture, so the states behind `j`, `k` and the
settings are reachable too: `--keys $'cl\r'` opens settings, steps the channels row
from `All` to `EU` and applies it, and each new share shows as `pending` until its
node's next heartbeat, which is the protocol rather than lag.

The run is started with `--scan wifi`, so what is drawn is the capture rather than the
scan pop-up in front of it. `--pick` leaves it off to draw the pop-up, and `--keys` then
answers it: `--pick --keys $'j\r'` starts Wi-Fi and Bluetooth. A `--scan` passed through
`-- ARGS` is used instead.

The binary is built before it is spawned rather than run through `cargo run`,
because a first `draw` writes only the cells it considers non-empty: cargo's
compile chatter would sit under the view for the rest of the render. Building
first also puts a compile error in front of you instead of inside the grid.

The simulator is what runs unless `--device` asks for the fleet on the desk. It needs
no hardware, and it is also what keeps the GPS search from opening every serial port on
the machine — so `--device` passes `--gps device`, unless the caller passes a GPS flag of
their own: the device's own receiver is read if it has one, and no host port is opened.
`--lat`/`--lon` pin a position for whatever that leaves unfixed.

Real nodes answer on their own schedule rather than an accelerated clock, which is what
`--after` and `--settle` default differently for: the device sends a share at once, but
the node's next heartbeat, up to 5 s away, is what shows it held, so a settings change read
a second later reads as pending when it is merely early.

The capture goes to a temporary database that is deleted on the way out, since `run`
otherwise leaves a `wartui-<date>.db` wherever it was started. `--db` keeps it instead,
which is worth having on hardware: what the fleet heard is not reproducible.

The settings go to a temporary `wartui.toml` that starts empty and is deleted the same way, since
`run` saves the settings modal and a `--device` that answers to whichever config it was given,
and the operator's own is not a render's to change. Nor is it read, so a render depends on nothing
about the machine. `--config` passed through `-- ARGS` is used instead. A bare `--device` therefore
has no remembered device and finds the board by sweeping the attached wartui devices, so naming the
device is the way to avoid opening another one. A `--device` render also drives the real fleet:
`run` starts the device's scan on the pool it holds, on otherwise default host settings, so
the screen is not the operator's own setup, and `--scan wifi-bt` gives one of its nodes
Bluetooth. Its closing `q` stops the scan.
"""

import argparse
import codecs
import fcntl
import json
import os
import re
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import time

try:
    import pyte
except ImportError:
    sys.exit("pyte is not installed: dnf install python3-pyte, or pip install pyte")

# Somewhere with enough access points to be worth drawing, and the same position
# the READMEs use in their examples.
DEFAULT_LAT, DEFAULT_LON = 37.7749, -122.4194

PLAIN = ("default", "default", False, False)

# `--device` given without a value: wartui finds the board, exactly as it does when its
# own `--device` is left off. A sentinel rather than a string, so no port could name it.
DETECT = object()

DEFAULT_SIM_NODES = 3

# How long to let the fleet fill in, and how long to leave a key to land, when nothing on
# the command line says. A simulated fleet runs on its own clock and has settled in well
# under a second. A real one shows a share held only on the node's next heartbeat, which
# comes every five seconds once the node is assigned, so a screen read any sooner than this
# shows a share that is still on its way as one that never arrives.
SIM_AFTER, SIM_SETTLE = 4.0, 1.0
DEVICE_AFTER, DEVICE_SETTLE = 15.0, 15.0

# How much of what the child writes after `q` to keep, and how much of that to report if it
# never gave the terminal back, when all of it is the end of a frame.
TAIL_CHARS, TAIL_WITHOUT_LEAVING = 16384, 200
LEAVE_ALT_SCREEN = "\x1b[?1049l"
# Terminal escape sequences, then any control character but a newline.
CONTROL = re.compile(
    r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-_]|[\x00-\x09\x0b-\x1f\x7f]"
)


def build():
    """Build wartui and return the binary, letting cargo diagnose to our own stderr.

    Cargo is asked where it put the binary rather than being assumed to have put
    it under `debug/`: a `build.target` in anyone's cargo config moves it under
    the triple, and a build that succeeds followed by a spawn that cannot find
    what it built is a confusing way to learn that.
    """
    built = subprocess.run(
        ["cargo", "build", "-q", "-p", "wartui", "--message-format", "json-render-diagnostics"],
        stdout=subprocess.PIPE, text=True, check=True,
    )
    for line in built.stdout.splitlines():
        event = json.loads(line)
        if event.get("reason") == "compiler-artifact" and event.get("executable"):
            if event["target"]["name"] == "wartui":
                return event["executable"]
    sys.exit("cargo built nothing called wartui")


def spawn(command, cols, rows):
    """Start `command` on a pty of exactly this size, as its own session leader.

    The size is set on the child's end, `tty`, before the fork, so the first
    frame is already drawn at it: a view that lays out at 80 columns and is then
    told it has 200 is a different bug from the one being looked for. The session and the
    `TIOCSCTTY` are for crossterm, which reads keys from `/dev/tty` when there
    is one.
    """
    pty, tty = os.openpty()
    fcntl.ioctl(tty, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def session():
        os.setsid()
        fcntl.ioctl(0, termios.TIOCSCTTY, 0)

    proc = subprocess.Popen(command, stdin=tty, stdout=tty, stderr=tty, preexec_fn=session)
    os.close(tty)
    return proc, pty


def pump(pty, stream, decoder, proc, seconds):
    """Feed everything drawn for this long into `stream`; False if it stopped drawing.

    The decoder belongs to the whole render rather than to one call. A
    box-drawing character is three bytes and every frame is full of them, so a
    read that splits one across two pumps — which `--keys` guarantees — would
    lose it to a replacement glyph in a decoder that is then thrown away.

    A dead child is read as EOF or EIO on `pty`, our end, rather than as an exit
    status, so both are the same answer here.
    """
    deadline = time.monotonic() + seconds
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return True
        ready, _, _ = select.select([pty], [], [], min(remaining, 0.1))
        if not ready:
            if proc.poll() is not None:
                return False
            continue
        try:
            chunk = os.read(pty, 65536)
        except OSError:
            return False
        if not chunk:
            return False
        stream.feed(decoder.decode(chunk))


def press(pty, stream, decoder, proc, keys, settle):
    """Press each key and let the view redraw before the next one."""
    for key in keys:
        os.write(pty, key.encode())
        if not pump(pty, stream, decoder, proc, settle):
            return False
    return True


class Tail:
    """Stands in for a `pyte.Stream` once the frame is printed, keeping only the end."""

    def __init__(self):
        self.text = ""

    def feed(self, text):
        self.text = (self.text + text)[-TAIL_CHARS:]

    def last_words(self):
        """What the child wrote after giving the terminal back, as plain text.

        A failed commit or a panic is reported there, after the view has gone. A
        child that never gave the terminal back leaves the end of its last frame,
        so that is cut to the last few characters rather than printed whole.
        """
        before, left, after = self.text.rpartition(LEAVE_ALT_SCREEN)
        said = after if left else after[-TAIL_WITHOUT_LEAVING:]
        return CONTROL.sub("", said).strip()


def drain(pty, tail, decoder, proc, seconds):
    """Read what the child writes until it exits; False if it outlasts this.

    The frame is already printed, but `pty` has to be read to the end anyway. On
    macOS a process cannot finish exiting while its terminal holds output nobody
    has read: it sits in state `E`, where even SIGKILL does nothing, until the
    output is read or `pty` closes.
    """
    deadline = time.monotonic() + seconds
    if pump(pty, tail, decoder, proc, seconds):
        return proc.poll() is not None
    try:
        proc.wait(timeout=max(0, deadline - time.monotonic()))
    except subprocess.TimeoutExpired:
        return False
    return True


def stop(pty, proc):
    """Wait for it to go, and insist if it will not; what it wrote on the way out.

    `proc.returncode` is None afterward if it stayed. Nothing here waits without a
    deadline. A child that has closed its stdio and carried on reads exactly like
    one that has exited, and a render that hangs with the screen unprinted is worse
    than one that kills something.
    """
    tail = Tail()
    decoder = codecs.getincrementaldecoder("utf-8")("replace")
    for insist in (proc.terminate, proc.kill):
        if drain(pty, tail, decoder, proc, 5):
            return tail.last_words()
        insist()
    drain(pty, tail, decoder, proc, 5)
    return tail.last_words()


def quit_cleanly(pty, proc):
    """`q` commits the last batch; anything still running after that is signaled."""
    try:
        os.write(pty, b"q")
    except OSError:
        pass
    return stop(pty, proc)


def outcome(proc):
    """How the child ended, for a note on stderr."""
    if proc.returncode is None:
        return f"is still running as pid {proc.pid}"
    if proc.returncode < 0:
        return f"was killed by signal {-proc.returncode}"
    return f"exited with status {proc.returncode}"


def styled_runs(screen):
    """Every run of cells drawn in something other than the default style.

    The fleet table says what a node is doing in color as much as in words, so
    the grid on its own is only most of what was drawn.
    """
    for y in range(screen.lines):
        row = screen.buffer[y]
        start, style, text = 0, PLAIN, ""
        for x in range(screen.columns + 1):
            cell = row[x] if x < screen.columns else None
            here = (cell.fg, cell.bg, cell.bold, cell.reverse) if cell else PLAIN
            if here != style:
                if style != PLAIN and text.strip():
                    yield y, start, text, style
                start, style, text = x, here, ""
            if cell:
                text += cell.data


def describe(style):
    fg, bg, bold, reverse = style
    parts = [] if fg == "default" else [f"fg={fg}"]
    if bg != "default":
        parts.append(f"bg={bg}")
    if bold:
        parts.append("bold")
    if reverse:
        parts.append("reverse")
    return " ".join(parts)


def main(args):
    if (args.lat is None) != (args.lon is None):
        sys.exit("--lat and --lon go together; a half-given position is a wrong one")
    lat = DEFAULT_LAT if args.lat is None else args.lat
    lon = DEFAULT_LON if args.lon is None else args.lon

    device = args.device is not None
    if device and args.sim is not None:
        sys.exit("--device renders the fleet on the desk, and --sim a fake one; pick one")
    if args.after is None:
        args.after = DEVICE_AFTER if device else SIM_AFTER
    if args.settle is None:
        args.settle = DEVICE_SETTLE if device else SIM_SETTLE

    binary = args.bin or build()
    # The config is a temporary file from here on, and so is the capture unless `--db`
    # keeps it, so every way out of this function goes through the removal rather than
    # just the expected one.
    scratch = tempfile.mkdtemp(prefix="wartui-render-")
    try:
        db = args.db or os.path.join(scratch, "render.db")
        # Created here because `run` refuses a `--config` file that does not exist. Empty
        # is a valid config: every setting at its default.
        config = os.path.join(scratch, "wartui.toml")
        open(config, "x").close()
        return render(args, binary, db, config, lat, lon)
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def command_for(args, binary, db, config, lat, lon):
    """The `wartui run` this render is of: the simulator, or the boards attached."""
    command = [binary, "run", "--db", db]
    # A `--config` passed through means the caller has chosen, and clap refuses a second.
    if not any(arg == "--config" or arg.startswith("--config=") for arg in args.rest):
        command += ["--config", config]
    if args.device is None:
        command += ["--sim", str(DEFAULT_SIM_NODES if args.sim is None else args.sim)]
    else:
        if args.device is not DETECT:
            command += ["--device", args.device]
        # Not simulating means `run` goes looking for a receiver, opening every attached
        # port that is not an Espressif board. `--gps device` reads the device's own
        # receiver, if it has one, and opens no host port: a search is a poor thing to run
        # across someone's desk for the sake of a screenshot. Any GPS flag passed through
        # means the caller has chosen: `--gps` names a receiver, `--no-gps` reads none, and
        # `run` refuses `--gps-baud` beside `--gps device`.
        gps_flags = ("--gps", "--no-gps", "--gps-baud")
        chosen = any(
            arg in gps_flags or arg.startswith(("--gps=", "--gps-baud=")) for arg in args.rest
        )
        if not chosen:
            command += ["--gps", "device"]
    # The pop-up asks for the scan type unless one is given; `--pick` is how to see it.
    scan = any(arg == "--scan" or arg.startswith("--scan=") for arg in args.rest)
    if not args.pick and not scan:
        command += ["--scan", "wifi"]
    command += ["--lat", repr(lat), "--lon", repr(lon)]
    return command + args.rest


def render(args, binary, db, config, lat, lon):
    command = command_for(args, binary, db, config, lat, lon)

    screen = pyte.Screen(args.cols, args.rows)
    stream = pyte.Stream(screen)
    decoder = codecs.getincrementaldecoder("utf-8")("replace")
    proc, pty = spawn(command, args.cols, args.rows)
    try:
        drawing = pump(pty, stream, decoder, proc, args.after)
        if drawing:
            drawing = press(pty, stream, decoder, proc, args.keys, args.settle)

        # Read the screen while it is still being drawn on. What the view emits
        # on its way out is the terminal's business, not part of the frame.
        for line in screen.display:
            print(line.rstrip())
        if args.attrs:
            print()
            for y, x, text, style in styled_runs(screen):
                print(f"  {y:>3},{x:<3} {text.strip():<40} {describe(style)}")

        # The wait below can take seconds, and a caller's own timeout must not cost the frame.
        sys.stdout.flush()

        if drawing:
            said = quit_cleanly(pty, proc)
            if proc.returncode != 0:
                # The frame looks fine either way, and a `--db` capture may be incomplete.
                print(f"\n# wartui {outcome(proc)} after q", file=sys.stderr)
                if said:
                    print(said, file=sys.stderr)
                return 1
        else:
            # Whatever it managed to say is on the screen above — a clap usage
            # error, or a panic — so the note goes after it rather than into it.
            stop(pty, proc)
            print(f"\n# wartui stopped early: it {outcome(proc)}", file=sys.stderr)
            return 1
    finally:
        os.close(pty)
    return 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Render the running view as text.")
    parser.add_argument("--sim", type=int, metavar="NODES",
                        help=f"fake nodes to run; {DEFAULT_SIM_NODES} unless --device")
    parser.add_argument("--device", nargs="?", const=DETECT, metavar="PATH|MAC",
                        help="render the attached fleet instead, optionally naming the device")
    parser.add_argument("--cols", type=int, default=120, help="terminal width to lay out at")
    parser.add_argument("--rows", type=int, default=30, help="terminal height to lay out at")
    parser.add_argument("--after", type=float, metavar="SECONDS",
                        help=f"how long to let the fleet fill in first; {SIM_AFTER:g}s, "
                             f"or {DEVICE_AFTER:g}s with --device")
    parser.add_argument("--keys", default="", help="keys to press first, e.g. jjc")
    parser.add_argument("--pick", action="store_true",
                        help="leave --scan off, so the run asks for the scan type in its pop-up")
    parser.add_argument("--settle", type=float, metavar="SECONDS",
                        help=f"how long to let a key land; {SIM_SETTLE:g}s, or "
                             f"{DEVICE_SETTLE:g}s with --device")
    parser.add_argument("--attrs", action="store_true", help="also list everything drawn in color")
    parser.add_argument("--lat", type=float, help="position to record; both halves or neither")
    parser.add_argument("--lon", type=float)
    parser.add_argument("--bin", metavar="PATH", help="an existing binary, instead of building")
    parser.add_argument("--db", metavar="PATH",
                        help="keep the capture here, rather than in a temporary file")
    parser.add_argument("rest", nargs="*", metavar="-- ARGS", help="passed on to wartui run")
    sys.exit(main(parser.parse_args()))
