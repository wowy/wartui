#!/usr/bin/env python3
# Keep one copy of each Rust cache the phone workflows save on `main`.
#
#   tools/ci/prune_rust_caches.py [--apply]    prints what it would delete; deletes with --apply
#
# `Swatinem/rust-cache` ends each key in a hash of the Rust environment and one of the lockfile, so
# a change to either saves a full new copy, hundreds of megabytes, beside the old one. A restore
# takes the newest copy when no key matches exactly, so the older ones are not needed.
#
# A copy also grows. The action prunes `target/` by crate name and not by version, so a bumped
# crate's old build stays in every later copy. When a cache's newest copy passes `LIMIT`, it is
# deleted too, and the next run on `main` that builds it starts cold and saves a clean one.
#
# Only the caches in `KEY` on `REF` are touched. `bindings.yml` runs this once its builds are done.

import json
import re
import subprocess
import sys

REF = "refs/heads/main"
LIMIT = 800_000_000

# A cache is grouped by its name alone. `package-ios` keys on a hash of its build script as well,
# before the name, and a copy saved under another script is as stale as one under another lockfile.
KEY = re.compile(
    r"v0-rust-(?:[0-9a-f]{64}-)?(android-binding|package-ios|smoke)"
    r"-[^-]+-[^-]+-[0-9a-f]+-[0-9a-f]+"
)


def stale(caches: list[dict]) -> list[tuple[dict, str]]:
    """The copies to delete, each with the reason."""
    groups: dict[str, list[dict]] = {}
    for cache in caches:
        match = KEY.fullmatch(cache["key"])
        if match and cache["ref"] == REF:
            groups.setdefault(match[1], []).append(cache)

    doomed = []
    for _, copies in sorted(groups.items()):
        # GitHub writes every time in one UTC format, so the text sorts by time.
        newest, *older = sorted(copies, key=lambda c: c["created_at"], reverse=True)
        doomed += [(copy, "older copy") for copy in older]
        if newest["size_in_bytes"] > LIMIT:
            doomed.append((newest, f"over {megabytes(LIMIT)}"))
    return doomed


def megabytes(size: int) -> str:
    return f"{size / 1e6:.0f} MB"


def list_caches() -> list[dict]:
    listed = subprocess.run(
        ["gh", "api", "--paginate", "--jq", ".actions_caches[]",
         f"repos/{{owner}}/{{repo}}/actions/caches?ref={REF}&per_page=100"],
        check=True, stdout=subprocess.PIPE, text=True,
    ).stdout
    return [json.loads(line) for line in listed.splitlines()]


def delete(cache: dict) -> None:
    done = subprocess.run(
        ["gh", "api", "--method", "DELETE",
         f"repos/{{owner}}/{{repo}}/actions/caches/{cache['id']}"],
        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
    )
    # GitHub may have evicted it since the listing.
    if done.returncode != 0 and "HTTP 404" not in done.stderr:
        sys.exit(f"could not delete {cache['key']}: {done.stderr.strip()}")


def main(args: list[str]) -> None:
    if args not in ([], ["--apply"]):
        sys.exit("usage: prune_rust_caches.py [--apply]")
    write = args == ["--apply"]
    doomed = stale(list_caches())
    for cache, reason in doomed:
        if write:
            delete(cache)
        verb = "deleted" if write else "would delete"
        print(f"{verb} {cache['key']} ({megabytes(cache['size_in_bytes'])}, {reason})")
    total = megabytes(sum(cache["size_in_bytes"] for cache, _ in doomed))
    print(f"{len(doomed)} copies, {total}")


if __name__ == "__main__":
    main(sys.argv[1:])
