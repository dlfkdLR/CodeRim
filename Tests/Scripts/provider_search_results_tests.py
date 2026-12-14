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
                self.assertEqual((root / "dashboard-candidate-build").read_text(), "revision phone\n")

    def test_restored_control_compiles_candidate_during_boot_without_reordering_visits(self):
        args = SimpleNamespace(optimized=True, reuse_reference_build=True, reuse_published_build=True,
                               restored_reference_products=True, wait_for_boot=True, device="phone")
        order = ["previous", "candidate", "candidate", "previous", "published"]
        revisions = {"candidate": "commit", "previous": DRIVER_FUNCTIONS["BRIDGE_CONTROL"],
                     "published": DRIVER_FUNCTIONS["PUBLISHED"]}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "search"
            root.mkdir()
            for suffix in ("reference", "published"):
                products = root.with_name(f"search-{suffix}-build") / "Build/Products"
                products.mkdir(parents=True)
                (products / "phone.xctestrun").touch()
            events = []
            handoff = root / "dashboard-candidate-build"

            def run(command, **kwargs):
                if command[0] == "xcodebuild":
                    if command[1] == "build-for-testing":
                        self.assertTrue(kwargs["check"])
                        self.assertEqual(kwargs["cwd"], root / "candidate")
                        self.assertEqual(command[command.index("-derivedDataPath") + 1], root / "candidate-build")
                        self.assertIn("generic/platform=iOS Simulator", command)
                        events.append("build")
                    else:
                        self.assertEqual(command[1], "test-without-building")
                        self.assertIn("platform=iOS Simulator,id=phone,arch=arm64", command)
                        if kwargs["cwd"] == root / "candidate":
                            self.assertFalse(handoff.exists())
                        events.append(command[-1].stem)
                elif command[2] == "bootstatus":
                    events.append("boot")
                return subprocess.CompletedProcess(command, 0)

            verify, record = Mock(), Mock()
            with patch("subprocess.run", side_effect=run), patch.dict(MEASURE_BUILDS.__globals__, {
                "record_results": record, "check_cached_products": verify,
                "stage": lambda revision, destination: destination.mkdir(),
            }), ExitStack() as clock:
                MEASURE_BUILDS(args, root, order, revisions, clock)
            visits = [f"{i}-{name}" for i, name in enumerate(order, 1)]
            self.assertEqual(events, ["build", "boot", *visits])
            self.assertEqual([call.args[2] for call in record.call_args_list], visits)
            self.assertEqual([call.args[1:] for call in verify.call_args_list],
                             [(revisions[k], False) for k in ("previous", "previous", "published")])
            self.assertEqual(handoff.read_text(), "commit phone\n")

    def test_standalone_pinned_control_checks_its_products_before_launch(self):
        args = SimpleNamespace(optimized=True, reuse_reference_build=True, reuse_published_build=False,
                               restored_reference_products=False, wait_for_boot=False, device="phone")
        revision = DRIVER_FUNCTIONS["BRIDGE_CONTROL"]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "search"
            (root / "previous").mkdir(parents=True)
            products = root.with_name("search-reference-build") / "Build/Products"
            built = products / "Release-iphonesimulator"
            for bundle in ("CodeRimMobile.app", "CodeRimMobileUITests-Runner.app", "CodeRimLiveActivity.appex"):
                (built / bundle).mkdir(parents=True)
                (built / bundle / "program").write_bytes(b"fixture")
            (products / "phone.xctestrun").write_bytes(b"manifest")
            receipt = products / "coderim-test-origin.json"
            binary = built / "CodeRimMobile.app/program"
            binary.chmod(0o755)

            def visit(invalid=False):
                with ExitStack() as cleanup:
                    run = cleanup.enter_context(patch("subprocess.run", return_value=subprocess.CompletedProcess([], 0)))
                    cleanup.enter_context(patch.dict(MEASURE_BUILDS.__globals__, {"record_results": Mock()}))
                    if invalid:
                        with self.assertRaises(ValueError):
                            MEASURE_BUILDS(args, root, ["previous"], {"previous": revision}, cleanup)
                        run.assert_not_called()
                    else:
                        MEASURE_BUILDS(args, root, ["previous"], {"previous": revision}, cleanup)
                        self.assertEqual(run.call_args.args[0][1], "test-without-building")

            visit()
            self.assertEqual(json.loads(receipt.read_bytes())["revision"], revision)
            args.restored_reference_products = True
            visit()
            binary.write_bytes(b"changed")
            visit(invalid=True)
            binary.write_bytes(b"fixture")
            binary.chmod(0o644)
            visit(invalid=True)
            binary.chmod(0o755)
            moved = receipt.rename(root / "saved.json")
            visit(invalid=True)
            receipt.symlink_to(moved)
            visit(invalid=True)

    def test_failed_candidate_never_marks_the_dashboard_build_ready(self):
        args = SimpleNamespace(optimized=True, reuse_published_build=False, reuse_reference_build=False,
                               wait_for_boot=False, device="phone")
        with tempfile.TemporaryDirectory() as directory, ExitStack() as cleanup:
            root = Path(directory)
            (root / "candidate").mkdir()
            (root / "dashboard-candidate-build").write_text("earlier passed visit")
            result = root / "1-candidate.xcresult"
            result.mkdir()
            (result / "Info.plist").touch()
            with patch("subprocess.run", return_value=subprocess.CompletedProcess([], 65)), patch.dict(
                MEASURE_BUILDS.__globals__, {"record_results": Mock(side_effect=JOURNEY_FAILED(SEARCH))}
            ):
                with self.assertRaises(JOURNEY_FAILED):
                    MEASURE_BUILDS(args, root, ["candidate"], {"candidate": "revision"}, cleanup)
            self.assertFalse((root / "dashboard-candidate-build").exists())

    def test_only_completed_and_verified_pinned_builds_are_offered_to_the_cache(self):
        order = ["previous", "candidate", "candidate", "previous", "published"]
        revisions = {"previous": DRIVER_FUNCTIONS["BRIDGE_CONTROL"], "candidate": "candidate",
                     "published": DRIVER_FUNCTIONS["PUBLISHED"]}
        for failed, restored, extra_manifest, ready in [
            (set(), False, False, True), ({1}, False, False, True), ({2, 3}, False, False, True),
            ({1, 4}, False, False, False), ({5}, False, False, False), (set(), True, False, False),
            (set(), False, True, False),
        ]:
            with self.subTest(failed=failed, restored=restored, extra_manifest=extra_manifest), tempfile.TemporaryDirectory() as directory:
                root = Path(directory) / "search"
                root.mkdir()
                output = root / "output"
                for label in set(order):
                    (root / label).mkdir()
                for suffix in ("reference", "published"):
                    products = root.with_name(f"search-{suffix}-build") / "Build/Products"
                    products.mkdir(parents=True)
                    (products / "phone.xctestrun").touch()
                args = SimpleNamespace(optimized=True, reuse_reference_build=True, reuse_published_build=True,
                                       wait_for_boot=False, restored_reference_products=restored, device="phone")
                outcomes = [JOURNEY_FAILED(SEARCH) if i in failed else None for i in range(1, 6)]
                def record(result, *args):
                    if extra_manifest and result.name == "5-published.xcresult":
                        (root.with_name("search-reference-build") / "Build/Products/second.xctestrun").touch()
                    outcome = outcomes.pop(0)
                    if outcome:
                        raise outcome

                checks = Mock()
                with ExitStack() as cleanup:
                    cleanup.enter_context(patch("subprocess.run", return_value=subprocess.CompletedProcess([], 0)))
                    cleanup.enter_context(patch.dict(MEASURE_BUILDS.__globals__, {
                        "record_results": record, "check_cached_products": checks,
                    }))
                    if extra_manifest:
                        with self.assertRaisesRegex(ValueError, "Expected one Xcode test run manifest for previous"):
                            MEASURE_BUILDS(args, root, order, revisions, cleanup, output)
                    elif failed:
                        with self.assertRaises(JOURNEY_FAILED):
                            MEASURE_BUILDS(args, root, order, revisions, cleanup, output)
                    else:
                        MEASURE_BUILDS(args, root, order, revisions, cleanup, output)
                verified = {call.args[1] for call in checks.call_args_list if call.kwargs == {"fresh": False}}
                self.assertEqual(verified, {revisions["previous"], revisions["published"]} if ready else set())
                self.assertEqual(output.read_text() if output.exists() else "", "reference-products-ready=true\n" if ready else "")

    def test_timing_series_must_be_reported_in_seconds(self):
        milliseconds = {**metric(CLOCK), "unitOfMeasurement": "ms"}
        with self.assertRaises(ValueError):
            self.record(sample(metric(CPU), milliseconds))

    def test_boolean_is_not_a_timing_sample(self):
        with self.assertRaises(ValueError):
            self.record(sample(metric(CPU, [True] + [1.0] * 6), metric(CLOCK)))


class ProviderFrameResultsTests(unittest.TestCase):
    def test_only_unique_exports_from_the_requested_test_and_device_are_eligible(self):
        parse = runpy.run_path(str(DRIVER.with_name("compare-frames.py")))["attachment_paths"]
        states = ("settled-provider-list", "settled-provider-match", "settled-no-provider")
        items = [{"deviceId": "phone", "exportedFileName": f"{i}.png",
                  "suggestedHumanReadableName": f"{state}_0_aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.png"}
                 for i, state in enumerate(states)]
        files = {f"{i}.png": (1, i) for i in range(3)}
        case = {"testIdentifier": SEARCH, "testIdentifierURL": SUITE_URL + SEARCH.removesuffix("()"),
                "attachments": items}
        self.assertEqual(parse([case], SEARCH, "phone", files), dict(zip(states, [["0.png"], ["1.png"], ["2.png"]])))
        with self.assertRaises(ValueError):
            parse([{**case, "testIdentifierURL": "test://wrong-target/"}], SEARCH, "phone", files)
        for field, value in (("deviceId", "other"), ("exportedFileName", None), ("exportedFileName", "../1.png"),
                             ("exportedFileName", "1.PNG")):
            with self.subTest(field=field, value=value):
                changed = [items[0], {**items[1], field: value}, items[2]]
                self.assertEqual(parse([{**case, "attachments": changed}], SEARCH, "phone", files),
                                 dict(zip(states, [["0.png"], [None], ["2.png"]])))
        items[1]["exportedFileName"] = "0.png"
        self.assertEqual(parse([case], SEARCH, "phone", files), dict(zip(states, [[None], [None], ["2.png"]])))

    def test_missing_frame_does_not_hide_other_states_or_pass(self):
        report_frames = runpy.run_path(str(DRIVER.with_name("compare-frames.py")))["frame_report"]
        names = ["1-candidate", "2-previous", "3-previous", "4-candidate", "5-published"]
        pixel = {"size": (10, 10), "sha256": "same"}
        captures = {s: dict.fromkeys(names, pixel) for s in ("list", "match")}
        del captures["match"]["2-previous"]
        errors = {"2-previous": {"match": "Missing PNG"}}
        result = report_frames({}, names, captures, errors, None, {})
        self.assertFalse(result["exact"])
        self.assertEqual(result["captureErrors"], errors)
        self.assertEqual(list(result["differentPixels"]["list"].values()), [0] * 10)
        self.assertEqual(list(result["differentPixels"]["match"].values()).count(None), 4)
        self.assertEqual(list(result["differentPixels"]["match"].values()).count(0), 6)

    def test_missing_visit_must_have_an_unambiguous_order(self):
        inputs = runpy.run_path(str(DRIVER.with_name("compare-frames.py")))["comparison_inputs"]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "source-revisions.json").write_text(json.dumps({
                "candidate": "a" * 40, "previous": "b" * 40,
                "published": "14c332b30fd35cd266b40a4f9384b4b065b63707"}))
            (root / "5-published.xcresult").mkdir()
            with self.assertRaises(ValueError):
                inputs(root, True, False)
            (root / "2-candidate.xcresult").mkdir()
            _, bundles = inputs(root, True, False)
            self.assertEqual([b.stem for b in bundles], [
                "1-previous", "2-candidate", "3-candidate", "4-previous", "5-published"])
            (root / "1-candidate.xcresult").mkdir()
            with self.assertRaises(ValueError):
                inputs(root, True, False)


if __name__ == "__main__":
    unittest.main()
