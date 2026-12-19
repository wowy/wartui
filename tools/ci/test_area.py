# Tests for `area.py`, on synthetic file lists.
#
#   python3 -I -m unittest discover -s tools/ci

import unittest

from area import classify, relabel


class Classify(unittest.TestCase):
    def test_one_area_with_most_lines_wins(self):
        files = [("crates/wartui-pager/src/view.rs", 80), ("crates/wartui-app/src/ops.rs", 20)]
        self.assertEqual(classify(files), "pager-app")

    def test_split_between_apps_is_shared(self):
        files = [("crates/wartui-pager/src/view.rs", 50), ("crates/wartui/src/tui/mod.rs", 50)]
        self.assertEqual(classify(files), "shared-apps")

    def test_split_between_phone_apps_is_mobile(self):
        files = [("android/app/src/main/Map.kt", 50), ("crates/wartui-mobile/src/lib.rs", 50)]
        self.assertEqual(classify(files), "mobile-apps")

    def test_markdown_and_lockfiles_do_not_count(self):
        files = [("crates/wartui/src/main.rs", 10), ("README.md", 500), ("Cargo.lock", 900)]
        self.assertEqual(classify(files), "terminal-app")

    def test_docs_and_ci_only_get_no_area(self):
        files = [
            ("docs/node-bus.md", 40),
            (".github/workflows/wartui.yml", 10),
            ("tools/ci/area.py", 5),
        ]
        self.assertIsNone(classify(files))

    def test_shared_crate_work_goes_to_the_app_it_is_for(self):
        files = [("crates/wartui-app/src/view.rs", 60), ("crates/wartui-pager/src/view.rs", 40)]
        self.assertEqual(classify(files), "pager-app")

    def test_shared_crates_alone_are_shared(self):
        files = [("crates/wartui-core/src/store.rs", 60), ("crates/wartui-app/src/ops.rs", 40)]
        self.assertEqual(classify(files), "shared-apps")

    def test_mostly_shared_change_stays_shared(self):
        files = [("crates/wartui-app/src/upload.rs", 90), ("crates/wartui/src/cli.rs", 10)]
        self.assertEqual(classify(files), "shared-apps")

    def test_binary_file_counts_for_its_area(self):
        self.assertEqual(classify([("android/app/src/main/res/icon.png", 0)]), "android-app")

    def test_wire_change_with_firmware_goes_to_firmware(self):
        files = [("crates/wartui-proto/src/bus.rs", 60), ("firmware/p4-bridge/src/main.rs", 40)]
        self.assertEqual(classify(files), "device-firmware")

    def test_split_between_node_and_bridge_is_device_firmware(self):
        files = [("firmware/node/src/main.rs", 50), ("firmware/p4-bridge/src/main.rs", 50)]
        self.assertEqual(classify(files), "device-firmware")

    def test_common_firmware_splits_between_both_firmwares(self):
        files = [("firmware/common/src/health.rs", 20), ("firmware/node/src/main.rs", 20)]
        self.assertEqual(classify(files), "node-firmware")


class Relabel(unittest.TestCase):
    def test_replaces_stale_area_labels(self):
        files = [("crates/wartui-pager/src/view.rs", 10)]
        add, remove = relabel({"terminal-app", "pager-app", "documentation"}, "wowy", files)
        self.assertEqual((add, remove), (set(), {"terminal-app"}))

    def test_area_manual_keeps_labels_set_by_hand(self):
        files = [("crates/wartui-pager/src/view.rs", 10)]
        self.assertEqual(relabel({"area-manual", "terminal-app"}, "wowy", files), (set(), set()))

    def test_dependabot_keeps_its_labels(self):
        files = [("firmware/node/Cargo.toml", 2)]
        self.assertEqual(relabel({"dependencies"}, "app/dependabot", files), (set(), set()))


if __name__ == "__main__":
    unittest.main()
