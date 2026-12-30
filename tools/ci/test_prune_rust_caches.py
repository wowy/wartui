# Tests for `prune_rust_caches.py`, on synthetic cache lists.
#
#   python3 -I -m unittest discover -s tools/ci

import unittest
from types import SimpleNamespace
from unittest import mock

import prune_rust_caches
from prune_rust_caches import LIMIT, REF, delete, stale

SMOKE = "v0-rust-smoke-Darwin-arm64-a72e6595-"
ANDROID = "v0-rust-android-binding-Linux-x64-15d7adf4-"
IOS = "-Darwin-arm64-a72e6595-"


def cache(key, day, size=400_000_000, ref=REF):
    created = f"2026-12-{day:02}T00:00:00Z"
    return {"id": day, "key": key, "ref": ref, "created_at": created, "size_in_bytes": size}


def doomed(caches):
    return [c["key"] for c, _ in stale(caches)]


class Stale(unittest.TestCase):
    def test_no_caches_delete_nothing(self):
        self.assertEqual(stale([]), [])

    def test_newest_copy_is_kept_whatever_the_order(self):
        caches = [cache(SMOKE + "aa", 2), cache(SMOKE + "bb", 3), cache(SMOKE + "cc", 1)]
        self.assertEqual(doomed(caches), [SMOKE + "aa", SMOKE + "cc"])

    def test_copy_under_another_rust_environment_is_older(self):
        old = "v0-rust-smoke-Darwin-arm64-5711143c-aa"
        self.assertEqual(doomed([cache(old, 1), cache(SMOKE + "aa", 2)]), [old])

    def test_ios_copy_under_another_build_script_is_older(self):
        old = "v0-rust-ios-binding-" + "a" * 64 + IOS + "aa"
        new = "v0-rust-ios-binding-" + "b" * 64 + IOS + "aa"
        self.assertEqual(doomed([cache(old, 1), cache(new, 2)]), [old])

    def test_each_cache_keeps_its_own_newest(self):
        ios = "v0-rust-ios-binding-" + "a" * 64 + IOS + "aa"
        caches = [cache(SMOKE + "aa", 1), cache(ANDROID + "aa", 2), cache(ios, 3)]
        self.assertEqual(stale(caches), [])

    def test_other_keys_are_ignored(self):
        caches = [
            cache(key, day, LIMIT + 1)
            for day in (1, 2)
            for key in (
                f"gradle-transforms-v2-{day}",
                f"android-binding-Linux-27.3.13750724-{day}",
                f"ios-binding-macOS-27.3-17E100-{day}",
                f"v0-rust-other-Linux-x64-15d7adf4-{day}",
            )
        ]
        self.assertEqual(stale(caches), [])

    def test_other_refs_are_ignored(self):
        branch = cache(SMOKE + "bb", 2, ref="refs/heads/topic")
        self.assertEqual(stale([cache(SMOKE + "aa", 1), branch]), [])

    def test_newest_copy_goes_only_past_the_limit(self):
        self.assertEqual(doomed([cache(SMOKE + "aa", 1, LIMIT)]), [])
        self.assertEqual(doomed([cache(SMOKE + "aa", 1, LIMIT + 1)]), [SMOKE + "aa"])


class Delete(unittest.TestCase):
    def run_delete(self, stderr):
        failed = SimpleNamespace(returncode=1, stderr=stderr)
        with mock.patch.object(prune_rust_caches.subprocess, "run", return_value=failed):
            delete(cache(SMOKE + "aa", 1))

    def test_copy_already_gone_is_not_an_error(self):
        self.run_delete("gh: Not Found (HTTP 404)")

    def test_other_failure_stops_the_run(self):
        with self.assertRaises(SystemExit):
            self.run_delete("gh: Resource not accessible by integration (HTTP 403)")


if __name__ == "__main__":
    unittest.main()
