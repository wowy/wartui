# Tests for `merge_xctestrun.py`, on synthetic test runs.
#
#   python3 -I -m unittest discover -s tools/ci

import unittest

from merge_xctestrun import merge


def target(name, hosted=False):
    made = {"BlueprintName": name, "PreferredScreenCaptureFormat": "screenRecording"}
    if hosted:
        made["IsAppHostedTestBundle"] = True
    return made


def run(*targets, version=2, configurations=1):
    return {
        "__xctestrun_metadata__": {"FormatVersion": version},
        "TestConfigurations": [{"TestTargets": list(targets)} for _ in range(configurations)],
    }


def merged(*runs):
    return merge(list(runs))["TestConfigurations"][0]["TestTargets"]


class Merge(unittest.TestCase):
    def test_every_run_s_targets_are_kept_with_the_app_hosted_one_last(self):
        targets = merged(run(target("Core")), run(target("App", hosted=True), target("UI")))
        self.assertEqual([t["BlueprintName"] for t in targets], ["Core", "UI", "App"])

    def test_no_target_records_the_screen(self):
        targets = merged(run(target("Core")), run(target("App", hosted=True)))
        self.assertEqual({t["PreferredScreenCaptureFormat"] for t in targets}, {"screenshots"})

    def test_another_format_is_refused(self):
        with self.assertRaisesRegex(ValueError, "format 1"):
            merge([run(target("Core")), run(target("App"), version=1)])

    def test_a_second_configuration_is_refused(self):
        with self.assertRaisesRegex(ValueError, "2 test configurations"):
            merge([run(target("Core"), configurations=2)])


if __name__ == "__main__":
    unittest.main()
