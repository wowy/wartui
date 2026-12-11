#!/usr/bin/env python3
# Name each failing test of a Gradle connected (emulator) run as a workflow error.
#
#   tools/ci/name-failing-tests.py <pattern>...
#
# Gradle names no failing test of a connected run, so the JUnit XML it wrote says which. Each
# pattern is a recursive glob, such as
# `android/app/build/outputs/androidTest-results/connected/**/TEST-*.xml`.

import glob
import sys
import xml.etree.ElementTree as ET


def main(patterns: list[str]) -> None:
    paths = sorted({path for pattern in patterns for path in glob.glob(pattern, recursive=True)})
    if not paths:
        print("No emulator test wrote a result.")
    for path in paths:
        try:
            cases = list(ET.parse(path).iter("testcase"))
        except ET.ParseError as error:
            print(f"{path} could not be read: {error}")
            continue
        for case in cases:
            name = f"{case.get('classname')}.{case.get('name')}"
            for outcome in [*case.iter("failure"), *case.iter("error")]:
                # Escaped, and each line of the message behind a bar: the runner reads a line
                # as a workflow command after stripping its leading spaces, so indenting alone
                # would not stop one.
                escaped = name.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
                print(f"::error::{escaped} failed")
                print(f"--- {name}")
                text = outcome.text or outcome.get("message") or ""
                print("\n".join(f"  | {line}" for line in text.splitlines()))


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: name-failing-tests.py <pattern>...")
    main(sys.argv[1:])
