import json
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
DRIVER = ROOT / "Scripts/rust_migration/mobile-provider-search/check-simulator.py"
RECORD_RESULTS = runpy.run_path(str(DRIVER))["record_results"]
SEARCH = "ProviderSearchMeasurement/testSearch()"
SUITE_URL = "test://com.apple.xcode/CodeRimMobile/CodeRimMobileUITests/"
CPU = "com.apple.dt.XCTMetric_CPU-dev.coderim.mobile.time"
CLOCK = "com.apple.dt.XCTMetric_Clock.time.monotonic"


def metric(name, values=None):
    return {"identifier": name, "unitOfMeasurement": "s", "measurements": [1.0] * 7 if values is None else values}


def sample(*metrics, device="phone"):
    return {"device": {"deviceId": device}, "metrics": list(metrics)}


class ProviderSearchResultsTests(unittest.TestCase):
    def record(self, *samples, devices=("phone",), test_suite=SUITE_URL, metric_suite=SUITE_URL):
        cases = [SEARCH, "ProviderSearchMeasurement/testSelectionTraits()"]
        nodes = [
            {"nodeType": "Test Case", "nodeIdentifier": case,
             "nodeIdentifierURL": test_suite + case.removesuffix("()"), "result": "Passed"}
            for case in cases
        ]
        tests = {"devices": [{"deviceId": d} for d in devices], "testNodes": nodes}
        performance = [{"testIdentifier": SEARCH, "testIdentifierURL": metric_suite + SEARCH.removesuffix("()"),
                        "testRuns": samples}]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with patch("subprocess.check_output", side_effect=[json.dumps(tests).encode(), json.dumps(performance).encode()]):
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

    def test_timing_series_must_be_reported_in_seconds(self):
        milliseconds = {**metric(CLOCK), "unitOfMeasurement": "ms"}
        with self.assertRaises(ValueError):
            self.record(sample(metric(CPU), milliseconds))

    def test_boolean_is_not_a_timing_sample(self):
        with self.assertRaises(ValueError):
            self.record(sample(metric(CPU, [True] + [1.0] * 6), metric(CLOCK)))


if __name__ == "__main__":
    unittest.main()
