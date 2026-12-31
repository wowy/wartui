#!/usr/bin/env python3
# Merge the test targets of several `.xctestrun` files into one, so one `xcodebuild` runs them all.
#
#   tools/ci/merge_xctestrun.py <out.xctestrun> <in.xctestrun>...
#
# `xcodebuild build-for-testing` writes one such file for each scheme it builds, and each `xcodebuild
# test-without-building` takes a while to start on a runner that has just booted a simulator, so the
# iOS app's job runs its suites from one file. The inputs must come from one derived data directory,
# and the output must go beside them: the paths inside start at the file's own directory.
#
# A target hosted in the app goes last, after the UI tests, which launch that same app. The other way
# round, the first UI test can launch it while the unit tests' copy is still ending, and fails with
# "Failed to get background assertion for target app".
#
# Each target's screen capture is set to screenshots: Xcode's default records the screen, and
# `.claude/rules/ci.md` says how that fails a UI test on a runner.

import plistlib
import sys


def merge(runs: list[dict]) -> dict:
    """The first run, holding every run's test targets."""
    merged, *others = runs
    configuration = only_configuration(merged)
    targets = list(configuration["TestTargets"])
    for run in others:
        targets += only_configuration(run)["TestTargets"]
    for target in targets:
        target["PreferredScreenCaptureFormat"] = "screenshots"
    # Stable, so the targets otherwise keep the order they came in.
    targets.sort(key=lambda t: t.get("IsAppHostedTestBundle", False))
    configuration["TestTargets"] = targets
    return merged


def only_configuration(run: dict) -> dict:
    version = run.get("__xctestrun_metadata__", {}).get("FormatVersion")
    if version != 2:
        raise ValueError(f"an .xctestrun of format {version}, not 2")
    configurations = run["TestConfigurations"]
    if len(configurations) != 1:
        raise ValueError(f"{len(configurations)} test configurations, not one")
    return configurations[0]


def main(args: list[str]) -> None:
    if len(args) < 2:
        sys.exit("usage: merge_xctestrun.py <out.xctestrun> <in.xctestrun>...")
    out, *paths = args
    runs = []
    for path in paths:
        with open(path, "rb") as file:
            runs.append(plistlib.load(file))
    try:
        merged = merge(runs)
    except ValueError as error:
        sys.exit(f"merge_xctestrun: {error}")
    with open(out, "wb") as file:
        plistlib.dump(merged, file)
    names = [t["BlueprintName"] for t in only_configuration(merged)["TestTargets"]]
    print(f"{', '.join(names)}: {out}")


if __name__ == "__main__":
    main(sys.argv[1:])
