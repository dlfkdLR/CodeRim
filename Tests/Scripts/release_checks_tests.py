"""Local contract tests for release verification. No GUI, credentials or device."""
from contextlib import redirect_stderr, redirect_stdout
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
KIT = ROOT / "Scripts/rust_migration/release_checks"
SPEC = importlib.util.spec_from_file_location("release_checks", KIT / "run.py")
tool = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(tool)


class ReleaseChecks(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.addCleanup(setattr, sys, "path", sys.path[:])
        self.work = Path(work.name).resolve()
        self.ref, self.cand, self.out = [self.work / name for name in ("정식 버전", "candidate", "out")]
        self.ref.mkdir()
        self.cand.mkdir()
        self.inputs = ["--reference", str(self.ref), "--candidate", str(self.cand), "--output", str(self.out)]

    def invoke(self, *args):
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            return tool.main(list(args))

    def test_all_five_plans_run_without_devices_or_inputs(self):
        self.assertEqual(set(tool.TARGETS), {"macos-arm64", "macos-x86_64", "windows-arm64",
                                             "windows-x64", "iphone"})
        for target in tool.TARGETS:
            with self.subTest(target=target):
                p = subprocess.run([sys.executable, "-IB", str(KIT / "run.py"),
                                    "--platform", target, "--plan"], cwd=self.work, capture_output=True,
                                   timeout=20)
                self.assertEqual(p.returncode, 0, p.stderr)
                self.assertTrue(p.stdout.strip())
        self.assertEqual(set(self.work.iterdir()), {self.ref, self.cand})

    def test_gate_graph(self):
        doc = json.loads((KIT / "gates.json").read_bytes())
        gates = {row["id"]: row for row in doc["gates"]}
        self.assertEqual(set(gates), set(range(1, 24)))
        self.assertEqual(set(doc["tracks"]), set("ABCDEFGH"))
        self.assertEqual(self.invoke("--status"), 0)
        for n, row in gates.items():
            self.assertEqual(self.invoke("--gate", str(n)), 0)
            for field in ("state", "name", "tracks", "remaining", "exitCriteria", "environment",
                          "code", "commits", "result", "evidence"):
                self.assertTrue(row[field], (n, field))
            self.assertLessEqual(set(row["tracks"]), set(doc["tracks"]))
            if row["state"] == "외부 환경에 의해 차단":
                self.assertTrue(row["externalBlocker"])
            stack, seen = list(row["dependsOn"]), set()
            while stack:
                dep = stack.pop()
                self.assertNotEqual(n, dep)
                if dep not in seen:
                    stack.extend(gates[dep]["dependsOn"])
                    seen.add(dep)
            if row["state"] == "검증 완료":
                self.assertTrue(all(gates[d]["state"] == row["state"] for d in seen))

    def test_desktop_needs_explicit_isolation_and_native_process(self):
        with patch.object(tool, "host", return_value="macos-arm64"):
            with self.assertRaises(SystemExit):
                self.invoke("--platform", "macos-arm64", *self.inputs)
            with self.assertRaises(SystemExit):
                self.invoke("--platform", "windows-x64", "--isolated-desktop", *self.inputs)
        self.assertFalse(self.out.exists())

    def test_protect_inputs_and_existing_directories(self):
        for dest in (self.cand, self.cand / "nested", self.ref / "out"):
            with self.assertRaises(SystemExit):
                self.invoke("--platform", "iphone", *self.inputs[:-1], str(dest))
        with self.assertRaises(SystemExit):
            self.invoke("--platform", "iphone", "--reference", str(self.ref), "--candidate", str(self.ref))
        self.assertFalse(list(self.cand.iterdir()))
        self.assertFalse(list(self.ref.iterdir()))

    def test_incomplete_phone_input_is_blocked_and_verifiable(self):
        self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 2)
        self.assertEqual(self.invoke("--verify", str(self.out)), 2)
        orig = (self.out / "report.json").read_bytes()
        self.assertNotIn(str(self.ref).encode(), orig)
        self.assertNotIn(str(self.cand).encode(), orig)
        with self.assertRaises(SystemExit):
            self.invoke("--platform", "iphone", *self.inputs)
        self.assertEqual((self.out / "report.json").read_bytes(), orig)

    def test_any_failure_wins_and_tampering_is_detected(self):
        def collect(args, root, out):
            (out / "original").write_bytes(b"fixture")
            return {"checks": [dict(name=s, status=s, detail="fixture")
                               for s in ("UNVERIFIED", "BLOCKED", "FAIL", "PASS")]}
        with patch.object(tool.importlib, "import_module") as load:
            load.return_value.run.side_effect = collect
            load.return_value.__file__ = __file__
            self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 1)
        report = json.loads((self.out / "report.json").read_bytes())
        self.assertEqual(report["status"], "FAIL")
        self.assertIn("original", report["evidenceSHA256"])
        with self.assertRaises(ValueError):
            (self.out / "original").write_bytes(b"changed")
            tool.verify(self.out)
        (self.out / "original").unlink()
        self.assertEqual(self.invoke("--verify", str(self.out)), 1)

    def test_new_artifact_and_changed_verdict_invalidate_inventory(self):
        self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 2)
        extra = self.out / "unrecorded"
        extra.touch()
        self.assertEqual(self.invoke("--verify", str(self.out)), 1)
        extra.unlink()
        path = self.out / "report.json"
        report = json.loads(path.read_bytes())
        report["status"] = "PASS"
        path.write_text(json.dumps(report))
        self.assertEqual(self.invoke("--verify", str(self.out)), 1)

    def test_even_rehashed_partial_pass_is_invalid(self):
        self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 2)
        path = self.out / "report.json"
        report = json.loads(path.read_bytes())
        report["status"] = "PASS"
        report["results"]["checks"] = [dict(name="only one", status="PASS", detail="incomplete")]
        path.write_text(json.dumps(report))
        (self.out / "report.sha256").write_bytes((tool.digest(path) + "\n").encode("ascii"))
        self.assertEqual(self.invoke("--verify", str(self.out)), 1)

    def test_windows_exe_and_public_source_roots_are_read_only(self):
        source = self.work / "source"
        source.mkdir()
        for folder in (self.cand, self.ref):
            (folder / "CodeRim.exe").touch()
        with patch.object(tool, "host", return_value="windows-x64"):
            migration = self.work / "migration"
            (migration / "Scripts/rust_migration").mkdir(parents=True)
            for folder in (self.cand, self.ref, source, migration):
                with self.assertRaises(SystemExit):
                    self.invoke("--platform", "windows-x64", "--isolated-desktop", "--repo", str(migration), "--reference-source",
                                str(source), "--reference", str(self.ref / "CodeRim.exe"), "--candidate",
                                str(self.cand / "CodeRim.exe"), "--output", str(folder / "results"))
                self.assertFalse((folder / "results").exists())

    def test_bad_collection_never_passes(self):
        for checks in [[], [{"name": "missing", "status": "PASS"}], [None],
                       [{"name": "x", "status": "SKIPPED", "detail": "y"}]]:
            with self.assertRaises(ValueError):
                tool.status(checks)
        with patch.object(tool.importlib, "import_module") as load:
            load.return_value.__file__ = __file__
            load.return_value.run.side_effect = TimeoutError("private local details")
            self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 1)
        self.assertNotIn(b"private local details", (self.out / "report.json").read_bytes())

    def test_links_cannot_escape_inventory(self):
        try:
            (self.cand / "link").symlink_to(self.ref, target_is_directory=True)
        except OSError:
            self.skipTest("Link creation is unavailable")
        with self.assertRaises(ValueError):
            tool.fingerprints(self.cand)
        with self.assertRaises(SystemExit):
            self.invoke("--platform", "iphone", "--reference", str(self.cand / "link"),
                        "--candidate", str(self.cand))


if __name__ == "__main__":
    unittest.main()
