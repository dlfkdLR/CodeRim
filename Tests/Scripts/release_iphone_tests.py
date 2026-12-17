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
