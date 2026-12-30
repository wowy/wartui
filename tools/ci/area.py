#!/usr/bin/env python3
# Give a pull request one area label, which `.github/release.yml` files its release note under.
#
#   tools/ci/area.py pr <number>                 label one PR (the labeler workflow runs this)
#   tools/ci/area.py since <tag> [--apply]       relabel every PR merged since a tag; prints only
#                                                unless --apply
#
# GitHub files a PR under the first category one of its labels matches, so a PR that carries
# several areas lands under whichever is listed first. This script weighs the PR instead: it sums
# the lines each area's files changed, and gives the PR the one area that holds most of them.
#
# - One area holding at least `MAJORITY` of the counted lines wins.
# - Otherwise the lines outside the shared crates decide, since those crates serve whichever app
#   or firmware the rest is for: one area holding `MAJORITY` of them wins. A change that is
#   `MAJORITY` shared stays shared: its few lines elsewhere are call sites, not what it is for.
# - Otherwise a group does, when its members together hold that share of them: the Android and
#   iOS apps with the code they share are `mobile-apps`, and the node with the rest of the device
#   is `device-firmware`.
# - Otherwise the change is spread over the apps, and the PR is `shared-apps`.
# - A PR with no counted lines, such as one of docs or CI only, gets no area and falls through to
#   the categories after the areas.
#
# Markdown and lockfiles are not counted, as in `release.yml`'s `verify`. A path no area owns,
# such as `.github/` or the root `Cargo.toml`, is not counted either. A PR labeled `area-manual`
# keeps the area set by hand, and a Dependabot PR keeps `dependencies` alone.

import json
import subprocess
import sys
from fnmatch import fnmatchcase

MAJORITY = 0.7
MANUAL = "area-manual"
SHARED = "shared-apps"

# The first pattern a path matches decides its area. `None` leaves the path uncounted. A tuple
# splits the path's lines evenly between the areas, for code that two of them build.
AREAS: list[tuple[str, str | tuple[str, ...] | None]] = [
    ("*.md", None),
    ("*Cargo.lock", None),
    ("*Package.resolved", None),
    ("crates/wartui-pager/*", "pager-app"),
    ("crates/wartui-central/*", "pager-app"),
    ("tools/pager/*", "pager-app"),
    ("android/app/*", "android-app"),
    ("tools/android/previews.sh", "android-app"),
    ("ios/*", "ios-app"),
    ("tools/ios/*", "ios-app"),
    ("crates/wartui-ffi/*", "mobile-apps"),
    ("crates/wartui-bindgen/*", "mobile-apps"),
    ("crates/wartui-mobile/*", "mobile-apps"),
    ("android/*", "mobile-apps"),
    ("tools/android/*", "mobile-apps"),
    ("crates/wartui-proto/*", SHARED),
    ("crates/wartui-bridge/*", SHARED),
    ("crates/wartui-core/*", SHARED),
    ("crates/wartui-app/*", SHARED),
    ("crates/wartui-usb/*", SHARED),
    ("crates/wartui/*", "terminal-app"),
    ("crates/wartui-desktop/*", "terminal-app"),
    ("tools/ci/*", None),
    ("tools/*", "terminal-app"),
    ("firmware/node/*", "node-firmware"),
    ("firmware/common/*", ("node-firmware", "device-firmware")),
    ("firmware/*", "device-firmware"),
]

# Areas that are part of a wider one. A split among them goes to the group: the phone apps with
# the code they share, and the node with the rest of the device.
GROUPS = {
    "android-app": "mobile-apps",
    "ios-app": "mobile-apps",
    "node-firmware": "device-firmware",
}

LABELS = {
    SHARED, "terminal-app", "mobile-apps", "android-app", "ios-app", "pager-app", "node-firmware",
    "device-firmware",
}


def area_of(path: str) -> str | tuple[str, ...] | None:
    for pattern, area in AREAS:
        if fnmatchcase(path, pattern):
            return area
    return None


def weigh(files: list[tuple[str, int]]) -> dict[str, float]:
    """Changed lines per area, from (path, lines changed) pairs.

    A file counts as at least one line: a binary file or a rename reports none, and would
    otherwise leave its area weightless.
    """
    weights: dict[str, float] = {}
    for path, lines in files:
        area = area_of(path)
        if area is None:
            continue
        areas = area if isinstance(area, tuple) else (area,)
        for each in areas:
            weights[each] = weights.get(each, 0) + max(lines, 1) / len(areas)
    return weights


def majority(weights: dict[str, float]) -> str | None:
    """The area holding at least `MAJORITY` of these lines, if one does."""
    total = sum(weights.values())
    if total == 0:
        return None
    area, lines = max(weights.items(), key=lambda item: item[1])
    return area if lines >= MAJORITY * total else None


def classify(files: list[tuple[str, int]]) -> str | None:
    """The one area label a PR with these changed files gets, or `None` for no area."""
    weights = weigh(files)
    if not weights:
        return None
    if area := majority(weights):
        return area
    # Short of a shared majority, the shared crates serve whichever front end or firmware the rest
    # of the change is for, so the rest decides: a Pager feature built half in `wartui-app` is the
    # Pager's.
    rest = {area: lines for area, lines in weights.items() if area != SHARED}
    if area := majority(rest):
        return area
    groups: dict[str, float] = {}
    for area, lines in rest.items():
        group = GROUPS.get(area, area)
        groups[group] = groups.get(group, 0) + lines
    return majority(groups) or SHARED


def relabel(
    labels: set[str], author: str, files: list[tuple[str, int]]
) -> tuple[set[str], set[str]]:
    """The area labels to add and to remove, for a PR with these labels, author and files."""
    if MANUAL in labels or author == "dependabot[bot]" or author == "app/dependabot":
        return set(), set()
    area = classify(files)
    want = {area} if area else set()
    return want - labels, (labels & LABELS) - want


def gh(*args: str) -> str:
    return subprocess.run(["gh", *args], check=True, capture_output=True, text=True).stdout


def pr_files(number: int) -> list[tuple[str, int]]:
    pages = gh("api", "--paginate", "--slurp", f"repos/{{owner}}/{{repo}}/pulls/{number}/files")
    files = []
    for page in json.loads(pages):
        for file in page:
            files.append((file["filename"], file["additions"] + file["deletions"]))
    return files


def pr_info(number: int) -> tuple[str, set[str], str]:
    info = json.loads(gh("pr", "view", str(number), "--json", "title,labels,author"))
    return info["title"], {label["name"] for label in info["labels"]}, info["author"]["login"]


def apply(number: int, add: set[str], remove: set[str]) -> None:
    if not add and not remove:
        return
    args = ["pr", "edit", str(number)]
    for label in sorted(add):
        args += ["--add-label", label]
    for label in sorted(remove):
        args += ["--remove-label", label]
    gh(*args)


def label_one(number: int) -> None:
    _, labels, author = pr_info(number)
    add, remove = relabel(labels, author, pr_files(number))
    apply(number, add, remove)
    print(f"#{number}: +{sorted(add)} -{sorted(remove)}")


def label_since(tag: str, write: bool) -> None:
    date = subprocess.run(["git", "log", "-1", "--format=%cI", tag], check=True,
                          capture_output=True, text=True).stdout.strip()
    prs = json.loads(gh("pr", "list", "--state", "merged", "--search", f"merged:>={date}",
                        "--limit", "1000", "--json", "number"))
    by_area: dict[str, list[str]] = {}
    for number in sorted(pr["number"] for pr in prs):
        title, labels, author = pr_info(number)
        add, remove = relabel(labels, author, pr_files(number))
        after = (labels | add) - remove
        area = next(iter(sorted(after & LABELS)), None) or "(no area)"
        change = f"  +{sorted(add)} -{sorted(remove)}" if add or remove else ""
        by_area.setdefault(area, []).append(f"#{number} {title}{change}")
        if write:
            apply(number, add, remove)
    for area in sorted(by_area):
        print(f"\n{area} ({len(by_area[area])})")
        for line in by_area[area]:
            print(f"  {line}")


def main(args: list[str]) -> None:
    if len(args) == 2 and args[0] == "pr":
        label_one(int(args[1]))
    elif len(args) in (2, 3) and args[0] == "since" and args[2:] in ([], ["--apply"]):
        label_since(args[1], write=args[2:] == ["--apply"])
    else:
        sys.exit("usage: area.py pr <number> | area.py since <tag> [--apply]")


if __name__ == "__main__":
    main(sys.argv[1:])
