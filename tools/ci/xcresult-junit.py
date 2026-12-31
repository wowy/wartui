#!/usr/bin/env python3
# Convert an Xcode result bundle's tests into JUnit XML, for the test count in a CI run's summary.
#
#   tools/ci/xcresult-junit.py <bundle.xcresult> <junit.xml> [TEST_BUNDLE...]
#
# `xcodebuild` and `xcresulttool` write no JUnit, and `swift test --xunit-output` cannot run the
# Swift package's test: the XCFramework has no macOS slice, so the suite runs in the iOS simulator.
# `xcresulttool get test-results tests` gives the bundle's tests as JSON, a tree of nodes; each
# "Test Case" node becomes one <testcase>. A parameterized test is one case, as Xcode counts it.
#
# Each TEST_BUNDLE named must have run a test, or it exits 1 once the file is written: one run holds
# several suites, and the count of all of them would hide one that ran nothing.
import json
import subprocess
import sys
import xml.etree.ElementTree as ET


def fail(message):
    print(f"xcresult-junit: {message}", file=sys.stderr)
    sys.exit(1)


def seconds(node):
    # `duration` is text for people ("4s", "1m 3s"); `durationInSeconds` is the number.
    if "durationInSeconds" in node:
        return float(node["durationInSeconds"])
    return None


def messages(node, kind):
    """The messages of a kind anywhere under a node, a parameterized test's arguments included."""
    found = []
    for child in node.get("children", []):
        if child.get("nodeType") == kind:
            found.append(child.get("name", ""))
        else:
            found.extend(messages(child, kind))
    return found


def bundles(nodes):
    """The number of test cases each test bundle ran, by the bundle's name."""
    counts = {}
    for node in nodes:
        if node.get("nodeType") in ("Unit test bundle", "UI test bundle"):
            ran = sum(1 for _ in cases(node.get("children", []), ""))
            counts[node.get("name")] = counts.get(node.get("name"), 0) + ran
        else:
            for name, ran in bundles(node.get("children", [])).items():
                counts[name] = counts.get(name, 0) + ran
    return counts


def cases(nodes, classname):
    for node in nodes:
        kind = node.get("nodeType")
        if kind == "Test Case":
            yield classname, node
            continue
        if kind in ("Unit test bundle", "UI test bundle", "Test Suite"):
            inner = node.get("name", classname)
        else:
            inner = classname
        yield from cases(node.get("children", []), inner)


def main():
    if len(sys.argv) < 3:
        fail("usage: xcresult-junit.py <bundle.xcresult> <junit.xml> [TEST_BUNDLE...]")
    bundle, out, *expected = sys.argv[1:]

    command = ["xcrun", "xcresulttool", "get", "test-results", "tests", "--path", bundle]
    try:
        run = subprocess.run(command, capture_output=True, text=True)
    except FileNotFoundError:
        fail("xcrun is not on PATH")
    if run.returncode != 0:
        fail(f"xcresulttool could not read {bundle}: {run.stderr.strip()}")
    try:
        tree = json.loads(run.stdout)
    except json.JSONDecodeError as error:
        fail(f"xcresulttool wrote no JSON: {error}")

    suite = ET.Element("testsuite", name="xcresult")
    failures = errors = skipped = 0
    total = 0.0
    for classname, node in cases(tree.get("testNodes", []), "xcresult"):
        case = ET.SubElement(suite, "testcase", classname=classname, name=node.get("name", ""))
        time = seconds(node)
        if time is not None:
            case.set("time", f"{time:.3f}")
            total += time
        result = node.get("result")
        if result == "Failed":
            failures += 1
            text = "\n".join(messages(node, "Failure Message")) or "failed"
            ET.SubElement(case, "failure", message=text.splitlines()[0]).text = text
        elif result == "Skipped":
            skipped += 1
            ET.SubElement(case, "skipped", message="\n".join(messages(node, "Skip Message")))
        elif result == "Expected Failure":
            # A known issue Xcode records and passes, so a pass here too, named.
            ET.SubElement(case, "system-out").text = "expected failure"
        elif result != "Passed":
            # A case that did not finish, such as one whose runner crashed, is not a pass.
            errors += 1
            ET.SubElement(case, "error", message=f"result: {result or 'none'}")

    count = len(suite)
    suite.set("tests", str(count))
    suite.set("failures", str(failures))
    suite.set("errors", str(errors))
    suite.set("skipped", str(skipped))
    suite.set("time", f"{total:.3f}")
    root = ET.Element("testsuites")
    root.append(suite)
    ET.ElementTree(root).write(out, encoding="utf-8", xml_declaration=True)
    print(f"{count} tests, {failures} failed, {errors} unfinished, {skipped} skipped: {out}")

    ran = bundles(tree.get("testNodes", []))
    for name, number in ran.items():
        print(f"  {name}: {number}")
    empty = [name for name in expected if not ran.get(name)]
    if empty:
        fail(f"no test ran in {', '.join(empty)}")


main()
