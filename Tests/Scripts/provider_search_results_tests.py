import json
from contextlib import ExitStack
from types import SimpleNamespace
import subprocess
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import Mock, patch


ROOT = Path(__file__).resolve().parents[2]
DRIVER = ROOT / "Scripts/rust_migration/mobile-provider-search/check-simulator.py"
DRIVER_FUNCTIONS = runpy.run_path(str(DRIVER))
RECORD_RESULTS = DRIVER_FUNCTIONS["record_results"]
MEASURE_BUILDS = DRIVER_FUNCTIONS["measure_builds"]
JOURNEY_FAILED = DRIVER_FUNCTIONS["ProviderJourneyFailed"]
SEARCH = "ProviderSearchMeasurement/testSearch()"
SUITE_URL = "test://com.apple.xcode/CodeRimMobile/CodeRimMobileUITests/"
CPU = "com.apple.dt.XCTMetric_CPU-dev.coderim.mobile.time"
CLOCK = "com.apple.dt.XCTMetric_Clock.time.monotonic"


def metric(name, values=None):
    return {"identifier": name, "unitOfMeasurement": "s", "measurements": [1.0] * 7 if values is None else values}


def sample(*metrics, device="phone"):
    return {"device": {"deviceId": device}, "metrics": list(metrics)}


class ProviderSearchResultsTests(unittest.TestCase):
    def record(self, *samples, devices=("phone",), test_suite=SUITE_URL, metric_suite=SUITE_URL, results=None,
               payload=None, extra_cases=()):
        cases = [SEARCH, "ProviderSearchMeasurement/testSelectionTraits()"]
        nodes = [
            {"nodeType": "Test Case", "nodeIdentifier": case,
             "nodeIdentifierURL": test_suite + case.removesuffix("()"), "result": (results or {}).get(case, "Passed")}
            for case in [*cases, *extra_cases]
        ]
        tests = {"devices": [{"deviceId": d} for d in devices], "testNodes": nodes}
        performance = [{"testIdentifier": SEARCH, "testIdentifierURL": metric_suite + SEARCH.removesuffix("()"),
                        "testRuns": samples}]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with patch("subprocess.check_output", side_effect=[json.dumps(tests).encode(), json.dumps(performance if payload is None else payload).encode()]):
                RECORD_RESULTS(root / "measurements.xcresult", root, "fixture", "phone")

    def test_requested_device_supplies_both_measurements(self):
        self.record(sample(metric(CPU), metric(CLOCK), device="other"),
                    sample(metric(CPU), metric(CLOCK), metric("cycles")))

    def test_series_must_come_from_one_device_run(self):
        with self.assertRaises(ValueError):
            self.record(sample(metric(CPU)), sample(metric(CLOCK)))
        with self.assertRaises(ValueError):
            self.record(sample(metric(CPU), metric(CLOCK)), sample(metric(CPU), metric(CLOCK)))

    def test_duplicate_series_cannot_hide_results(self):
        for name in (CPU, CLOCK):
            for first in (metric(name), metric(name, [1.0])):
                with self.subTest(name=name, length=len(first["measurements"])), self.assertRaises(ValueError):
                    self.record(sample(first, metric(CPU), metric(CLOCK)))

    def test_results_must_identify_the_requested_simulator_and_test_bundle(self):
        for changes in ({"devices": ("other",)}, {"devices": ("phone", "other")},
                        {"test_suite": "test://other/"}, {"metric_suite": "test://other/"}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.record(sample(metric(CPU), metric(CLOCK)), **changes)

    def test_only_finished_failures_on_the_requested_device_and_suite_are_recoverable(self):
        for failed in [SEARCH, "ProviderSearchMeasurement/testSelectionTraits()"]:
            with self.subTest(failed=failed), self.assertRaisesRegex(JOURNEY_FAILED, "ProviderSearchMeasurement"):
                self.record(sample(metric(CPU), metric(CLOCK)), results={failed: "Failed"})
        for changes in [{"test_suite": "test://other/"}, {"devices": ("other",)},
                        {"results": {SEARCH: "Failed", "ProviderSearchMeasurement/testSelectionTraits()": "Skipped"}}]:
            opts = {"results": {SEARCH: "Failed"}, **changes}
            with self.subTest(changes=changes), self.assertRaises(ValueError) as exc:
                self.record(**opts)
            self.assertNotIsInstance(exc.exception, JOURNEY_FAILED)

    def test_failed_case_cannot_hide_unknown_tests_or_malformed_measurements(self):
        traits = "ProviderSearchMeasurement/testSelectionTraits()"
        for options in [
            {"results": {SEARCH: "Failed"}, "payload": {}},
            {"results": {SEARCH: "Failed"}, "extra_cases": ("Unknown/testUnexpected()",)},
            {"results": {traits: "Failed"}, "payload": []},
        ]:
            with self.subTest(options=options), self.assertRaises(ValueError) as exc:
                self.record(**options)
            self.assertNotIsInstance(exc.exception, JOURNEY_FAILED)
        with self.assertRaises(JOURNEY_FAILED):
            self.record(results={SEARCH: "Failed"}, payload=[])

    def test_visits_continue_after_test_failure_and_the_batch_still_fails(self):
        order = ["previous", "candidate", "candidate", "previous", "published"]
        args = SimpleNamespace(optimized=True, reuse_published_build=False, reuse_reference_build=False,
                               wait_for_boot=False, device="phone")
        with tempfile.TemporaryDirectory() as directory, ExitStack() as cleanup:
            root = Path(directory)
            for label in set(order):
                (root / label).mkdir()
            def xcode(command, **kwargs):
                result = Path(command[-1])
                result.mkdir()
                (result / "Info.plist").touch()
                return subprocess.CompletedProcess(command, 65 if result.name.startswith("1-") else 0)

            outcomes = [JOURNEY_FAILED(SEARCH), None, None, JOURNEY_FAILED(SEARCH), None]
            record = Mock(side_effect=outcomes)
            with patch("subprocess.run", side_effect=xcode) as builds, patch.dict(
                MEASURE_BUILDS.__globals__, {"record_results": record}
            ):
                with self.assertRaisesRegex(JOURNEY_FAILED, "1-previous.*4-previous"):
                    MEASURE_BUILDS(args, root, order, dict.fromkeys(order, "revision"), cleanup)
                self.assertEqual([call.args[2] for call in record.call_args_list],
                                 [f"{i}-{label}" for i, label in enumerate(order, 1)])
                self.assertEqual([call.args[0][1] for call in builds.call_args_list],
                                 ["test", "test", "test-without-building", "test-without-building", "test"])

    def test_timing_series_must_be_reported_in_seconds(self):
        milliseconds = {**metric(CLOCK), "unitOfMeasurement": "ms"}
        with self.assertRaises(ValueError):
            self.record(sample(metric(CPU), milliseconds))

    def test_boolean_is_not_a_timing_sample(self):
        with self.assertRaises(ValueError):
            self.record(sample(metric(CPU, [True] + [1.0] * 6), metric(CLOCK)))


if __name__ == "__main__":
    unittest.main()
