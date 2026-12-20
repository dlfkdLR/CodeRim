"""Offline iPhone evidence tests using synthetic metadata and no device access."""
import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
KIT = ROOT / "Scripts/rust_migration/release_checks"
SPEC = importlib.util.spec_from_file_location("release_iphone", KIT / "iphone.py")
iphone = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(iphone)


class ManualActions(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.out = Path(work.name)
        self.args = SimpleNamespace(reference=self.out / "reference", candidate=self.out / "candidate", device=None)
        self.ref, self.cand = [
            dict(source="physical-iphone", dedicatedFixture=True, bundleID="dev.coderim.mobile",
                 executableSHA256=hashlib.sha256(build).hexdigest(), protocolSHA256=hashlib.sha256(b"same").hexdigest(),
                 extensionSHA256=hashlib.sha256(build + b"-extension").hexdigest(),
                 sourceCommit=iphone.REFERENCE_COMMIT if build == b"published" else hashlib.sha256(build).hexdigest()[:40],
                 installOrder=1 if build == b"published" else 2, supportsDynamicIsland=True,
                 observed=dict.fromkeys(iphone.STATES, True))
            for build in (b"published", b"candidate")
        ]

    def collect(self, eligible=True):
        for folder, record in ((self.args.reference, self.ref), (self.args.candidate, self.cand)):
            folder.mkdir(exist_ok=True)
            (folder / "capture.json").write_text(json.dumps(record))
        with patch.object(iphone, "traces", return_value={}) as traces, \
                patch.object(iphone, "images", return_value=[{"changedPixels": 0}]) as images:
            result = iphone.run(self.args, ROOT, self.out)
        self.assertEqual((traces.call_count, images.call_count), (int(eligible), int(eligible)))
        if eligible:
            self.assertEqual(result, json.loads((self.out / "iphone-comparison.json").read_text()))
        self.assertNotIn("PASS", [row["status"] for row in result["checks"]])
        return result["checks"]

    def test_legacy_record_keeps_failures_and_requires_lock_screen_and_builds(self):
        for record in (self.ref, self.cand):
            record["observed"] = dict.fromkeys(iphone.LEGACY_STATES, True)
            for key in ("extensionSHA256", "sourceCommit", "installOrder", "supportsDynamicIsland"):
                del record[key]
        self.ref["observed"]["search"] = False
        checks = self.collect()
        self.assertEqual([row["status"] for row in checks], ["FAIL", "BLOCKED", "BLOCKED", "UNVERIFIED", "UNVERIFIED"])
        self.assertIn("reference/search", checks[0]["detail"])
        for side in ("reference", "candidate"):
            for action in ("lock-screen", "lock-screen-navigation", "lock-screen-accessibility"):
                self.assertIn(side + "/" + action, checks[1]["detail"])
        self.assertEqual(checks[2]["name"], "Live Activity builds")

    def test_lock_screen_actions_on_phones_without_an_island_are_still_reported(self):
        for record in (self.ref, self.cand):
            record["supportsDynamicIsland"] = False
            record["observed"].update({"island-compact": None, "island-expanded": None})
        self.cand["observed"].update({"lock-screen-navigation": False, "lock-screen-accessibility": None})
        checks = self.collect()
        self.assertIn("candidate/lock-screen-navigation", checks[0]["detail"])
        self.assertEqual(checks[0]["status"], "FAIL")
        self.assertIn("candidate/lock-screen-accessibility", checks[1]["detail"])
        self.assertIn("reference/island-compact", checks[1]["detail"])
        self.assertEqual((checks[2]["name"], checks[2]["status"]), ("Dynamic Island", "BLOCKED"))
        # Even a contradictory claim of successful Island observations cannot pass.
        for record in (self.ref, self.cand):
            record["observed"] = dict.fromkeys(iphone.STATES, True)
        self.assertEqual(self.collect()[0]["status"], "BLOCKED")

    def test_install_order_is_independent_of_role_and_declarations_are_unverified(self):
        self.ref["installOrder"], self.cand["installOrder"] = 2, 1
        # Two signed applications may contain the same unmodified extension.
        self.cand["extensionSHA256"] = self.ref["extensionSHA256"]
        self.assertEqual([row["status"] for row in self.collect()], ["UNVERIFIED"] * 3)
        result = json.loads((self.out / "iphone-comparison.json").read_text())
        self.assertEqual(result["declaredLiveActivityBuilds"]["candidate"]["installOrder"], 1)
        self.assertEqual(result["declaredLiveActivityBuilds"]["reference"]["sourceCommit"],
                         "14c332b30fd35cd266b40a4f9384b4b065b63707")

    def test_incomplete_identity_does_not_hide_failures_or_publish_raw_fields(self):
        self.ref["observed"]["lock-screen"] = False
        for invalid in (dict(extensionSHA256="private string"), dict(extensionSHA256=None),
                        dict(extensionSHA256=self.ref["executableSHA256"]), dict(extensionSHA256="0" * 64),
                        dict(sourceCommit=self.ref["sourceCommit"]), dict(sourceCommit="bad"),
                        dict(installOrder=True), dict(installOrder=1), dict(installOrder=3),
                        dict(supportsDynamicIsland=False), dict(supportsDynamicIsland=1)):
            with self.subTest(invalid=invalid), patch.dict(self.cand, invalid):
                checks = self.collect()
                self.assertEqual([row["status"] for row in checks], ["FAIL", "BLOCKED", "UNVERIFIED", "UNVERIFIED"])
                self.assertIn("reference/lock-screen", checks[0]["detail"])
                self.assertEqual(checks[1]["name"], "Live Activity builds")
                text = (self.out / "iphone-comparison.json").read_text()
                self.assertNotIn("private string", text)
                self.assertNotIn("declaredLiveActivityBuilds", text)
        self.ref["sourceCommit"], self.cand["sourceCommit"] = self.cand["sourceCommit"], self.ref["sourceCommit"]
        self.assertEqual(self.collect()[1]["name"], "Live Activity builds")

    def test_explicit_failure_survives_unavailable_followup_on_either_build(self):
        self.cand["observed"].update({"disconnect-confirmation": False, "disconnect-cancelled": None})
        self.ref["observed"].update({"device-menu": False, "disconnect-confirmation": None})
        checks = self.collect()
        self.assertEqual([row["status"] for row in checks], ["FAIL", "BLOCKED", "UNVERIFIED", "UNVERIFIED"])
        self.assertIn("reference/device-menu", checks[0]["detail"])
        self.assertIn("candidate/disconnect-confirmation", checks[0]["detail"])
        self.assertIn("reference/disconnect-confirmation", checks[1]["detail"])
        self.assertIn("candidate/disconnect-cancelled", checks[1]["detail"])

    def test_missing_is_blocked_and_never_a_reported_failure(self):
        self.ref["observed"]["search"] = None
        checks = self.collect()
        self.assertEqual([row["status"] for row in checks], ["BLOCKED", "UNVERIFIED", "UNVERIFIED"])
        self.assertIn("reference/search", checks[0]["detail"])

    def test_completed_steps_still_require_review(self):
        self.assertEqual([row["status"] for row in self.collect()], ["UNVERIFIED"] * 3)
        self.cand["observed"]["search"] = False
        checks = self.collect()
        self.assertEqual([row["status"] for row in checks], ["FAIL", "UNVERIFIED", "UNVERIFIED"])
        self.assertIn("candidate/search", checks[0]["detail"])
        self.assertNotIn("reference/search", checks[0]["detail"])

    def test_unknown_executable_preserves_reported_failures_without_comparing(self):
        self.cand["executableSHA256"] = None
        self.cand["observed"].update({"disconnect-confirmation": False, "disconnect-cancelled": None})
        checks = self.collect(False)
        self.assertEqual([row["status"] for row in checks], ["FAIL", "BLOCKED", "BLOCKED"])
        self.assertIn("candidate/disconnect-confirmation", checks[0]["detail"])
        self.assertIn("candidate/disconnect-cancelled", checks[1]["detail"])
        self.assertEqual(checks[2]["name"], "iPhone inputs")

    def test_partial_samples_never_use_a_subset_for_medians(self):
        sample = dict(tapFrame=12, readyFrame=24, fps=60, cpuSeconds=0.25, peakFootprintMiB=12)
        for folder, record in ((self.args.reference, self.ref), (self.args.candidate, self.cand)):
            runs = folder / "runs"
            runs.mkdir(parents=True)
            for name in ("01.trace", "02.trace"):
                (runs / name).mkdir()
            record["samples"] = [sample.copy(), sample.copy()]
            (folder / "capture.json").write_text(json.dumps(record))

        for key, missing in (("tapFrame", "launchMs"), ("readyFrame", "launchMs"), ("fps", "launchMs"),
                             ("cpuSeconds", "cpuSeconds"), ("peakFootprintMiB", "peakFootprintMiB")):
            with self.subTest(key=key), patch.dict(self.cand["samples"][0], {key: None}):
                (self.args.candidate / "capture.json").write_text(json.dumps(self.cand))
                targets = [(("test", "iPhone", "iOS"), f"toc{i}", f"trace{i}") for i in range(4)]
                with patch.object(iphone, "read_target", side_effect=targets), \
                        patch.object(iphone, "images", return_value=[{"changedPixels": 0}]):
                    result = iphone.run(self.args, ROOT, self.out)
                data = result["performance"]
                self.assertEqual(data["missingMetrics"], [missing])
                self.assertIsNone(data["candidate"][0][missing])
                self.assertIsNotNone(data["candidate"][1][missing])
                self.assertEqual(set(data["manualMedians"]), {"launchMs", "cpuSeconds", "peakFootprintMiB"} - {missing})
                self.assertEqual([row["status"] for row in result["checks"]],
                                 ["UNVERIFIED", "BLOCKED", "UNVERIFIED", "UNVERIFIED"])
        for invalid in (dict(tapFrame=-1), dict(fps=False), dict(readyFrame=10),
                        dict(cpuSeconds=float("inf")), dict(peakFootprintMiB=0)):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                iphone.metrics({**sample, **invalid})

    def timing_result(self, reference_rates, candidate_rates):
        targets = []
        for folder, record, rates in ((self.args.reference, self.ref, reference_rates),
                                      (self.args.candidate, self.cand, candidate_rates)):
            record["samples"] = []
            for i, fps in enumerate(rates, 1):
                (folder / "runs" / f"{i:02}.trace").mkdir(parents=True, exist_ok=True)
                record["samples"].append(dict(tapFrame=1, readyFrame=19, fps=fps,
                                              cpuSeconds=0.125 * i, peakFootprintMiB=31.5 + i))
                targets.append((("test", "iPhone", "iOS"), f"toc{len(targets)}", f"trace{len(targets)}"))
            (folder / "capture.json").write_text(json.dumps(record))
        with patch.object(iphone, "read_target", side_effect=targets), \
                patch.object(iphone, "images", return_value=[{"changedPixels": 1}]):
            return iphone.run(self.args, ROOT, self.out)

    def test_mixed_fps_blocks_only_launch_comparison_and_retains_failures(self):
        self.cand["observed"]["search"] = False
        for ref, cand in (((60, 60), (30, 30)), ((60, 30), (60, 30)), ((30, 60), (60, 60))):
            with self.subTest(reference=ref, candidate=cand):
                result = self.timing_result(ref, cand)
                data = result["performance"]
                self.assertEqual(set(data["manualMedians"]), {"cpuSeconds", "peakFootprintMiB"})
                self.assertEqual(data["manualMedians"]["cpuSeconds"]["candidateMedian"], 0.1875)
                self.assertEqual(data["manualMedians"]["peakFootprintMiB"]["referenceMedian"], 33.0)
                self.assertEqual(data["mixedFrameRates"], [30, 60])
                for side, rates in (("reference", ref), ("candidate", cand)):
                    self.assertEqual([row["fps"] for row in data[side]], list(rates))
                    self.assertEqual([row["launchMs"] for row in data[side]], [18000 / fps for fps in rates])
                checks = {row["name"]: row for row in result["checks"]}
                self.assertEqual(checks["Launch timing"]["status"], "BLOCKED")
                self.assertIn("fps", checks["Launch timing"]["detail"])
                self.assertEqual(checks["Manual actions"]["status"], "FAIL")
                self.assertEqual(checks["Full PNGs"]["status"], "FAIL")

    def test_null_fps_and_conflicting_rates_are_reported_separately(self):
        result = self.timing_result((60, 60), (None, 30))
        self.assertEqual(result["performance"]["missingMetrics"], ["launchMs"])
        self.assertIsNone(result["performance"]["candidate"][0]["launchMs"])
        self.assertNotIn("launchMs", result["performance"]["manualMedians"])
        blocked = {row["name"] for row in result["checks"] if row["status"] == "BLOCKED"}
        self.assertEqual(blocked, {"Missing measurements", "Launch timing"})

    def test_fixed_integer_fps_still_compares_and_fractional_input_stays_invalid(self):
        data = self.timing_result((60, 60), (60, 60))["performance"]
        self.assertNotIn("mixedFrameRates", data)
        self.assertEqual(data["manualMedians"]["launchMs"],
                         dict(referenceMedian=300, candidateMedian=300, delta=0))
        for value in (60.0, 59.94):
            with self.subTest(fps=value):
                result = self.timing_result((60, 60), (60, value))
                self.assertNotIn("performance", result)
                self.assertIn(("Instruments", "BLOCKED"), [(r["name"], r["status"]) for r in result["checks"]])

    def test_other_png_failures_survive_a_missing_or_corrupt_pair(self):
        for folder, record in ((self.args.reference, self.ref), (self.args.candidate, self.cand)):
            (folder / "screens").mkdir(parents=True)
            (folder / "capture.json").write_text(json.dumps(record))
            for name in iphone.SCREENS:
                (folder / "screens" / (name + ".png")).touch()

        def decode(argv, **kwargs):
            if argv[0] == "pkg-config":
                return ""
            _, image, raw = argv
            if image == self.args.reference / "screens" / "settings.png":
                raise ValueError("Malformed image")
            delta = int(image == self.args.candidate / "screens" / "providers.png")
            raw.write_bytes(bytes([1, 2, 3, 255, 4, 5, 6, 255 - delta]))
            return b"2 1"

        (self.args.candidate / "screens" / "dashboard.png").unlink()
        with patch.object(iphone, "traces", return_value={}), patch.object(iphone, "png", return_value="digest"), \
                patch.object(iphone.subprocess, "run"), patch.object(iphone.subprocess, "check_output", side_effect=decode):
            result = iphone.run(self.args, ROOT, self.out)
        rows = {row["screen"]: row for row in result["screens"]}
        self.assertEqual(len(rows), 10)
        self.assertEqual(set(rows), {name + ".png" for name in iphone.SCREENS})
        self.assertEqual({name for name, row in rows.items() if row.get("blocked")}, {"dashboard.png", "settings.png"})
        self.assertEqual(rows["providers.png"]["changedPixels"], 1)
        self.assertEqual(rows["providers.png"]["bounds"], [1, 0, 1, 0])
        self.assertEqual([row["status"] for row in result["checks"]],
                         ["UNVERIFIED", "UNVERIFIED", "FAIL", "BLOCKED"])

    def test_valid_side_keeps_its_reports_when_the_other_capture_is_invalid(self):
        for side, valid, invalid in (("candidate", self.cand, self.ref), ("reference", self.ref, self.cand)):
            with self.subTest(side=side), patch.dict(valid["observed"], search=False, settings=None), \
                    patch.dict(invalid, source="simulator", observed=dict.fromkeys(iphone.STATES, False)):
                checks = self.collect(False)
                self.assertEqual([row["status"] for row in checks], ["FAIL", "BLOCKED", "BLOCKED"])
                self.assertEqual(checks[0]["detail"], "Reported failure in " + side + "/search")
                self.assertEqual(checks[1]["detail"], "Not observed in " + side + "/settings")
                self.assertIn("unconfirmed", checks[2]["detail"])

    def test_conflicting_builds_preserve_unconfirmed_actions_in_blocked_report(self):
        self.ref["observed"]["search"] = False
        self.cand["observed"]["device-menu"] = None
        for conflict in (dict(executableSHA256=self.ref["executableSHA256"]),
                         dict(protocolSHA256=self.ref["executableSHA256"])):
            with self.subTest(conflict=conflict), patch.dict(self.cand, conflict):
                row, = self.collect(False)
                self.assertEqual(row["status"], "BLOCKED")
                self.assertIn("Reported failure in reference/search", row["detail"])
                self.assertIn("Not observed in candidate/device-menu", row["detail"])

    def test_invalid_keys_types_and_provenance_still_block_before_comparison(self):
        steps = self.cand["observed"]
        steps.update(search=False, settings=None)
        for invalid in (dict(observed={k: v for k, v in steps.items() if k != "dashboard"}),
                        dict(observed=dict(steps, extra=None)), dict(observed=dict(steps, search=0)),
                        dict(observed=dict(steps, search="false")), dict(source="simulator"),
                        dict(dedicatedFixture=False), dict(executableSHA256=self.ref["executableSHA256"]),
                        dict(protocolSHA256=self.ref["executableSHA256"])):
            with self.subTest(invalid=invalid), patch.dict(self.cand, invalid):
                self.assertEqual([row["status"] for row in self.collect(False)], ["BLOCKED"])


if __name__ == "__main__":
    unittest.main()
