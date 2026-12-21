import base64
import hashlib
import json
import os
import struct
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest import mock

import source_pair

from source_pair import DENSE_SESSION, SESSION_END, compare, save_owned_png, settled_session_frame, valid_process_samples


def sample(frame="window", desktop="physical", different=0):
    backing = {"status": "fixture-not-visible"} if desktop is None else {
        "status": "controlled-frame-compared", "before": {"Complete": True, "Target": 1},
        "after": {"Complete": True, "Target": 1}, "physicalBgrSha256": desktop,
        "different": different, "exact": different == 0}
    return {"Width": 1, "Height": 1, "X": 0, "Y": 0, "fullClient": True,
            "independent": {"bgraSha256": frame, "varied": True}, "backing": backing}


class SessionListCapture(unittest.TestCase):
    def settle(self, *samples):
        return settled_session_frame(iter(samples).__next__)

    def test_process_samples_belong_to_one_app_and_follow_capture_order(self):
        def frame(pid=3, cpu=10, current=120, peak=150):
            return {"status": "compositor-owned-frame", "fixtureProcess": {"pid": pid, "cpuTicks100ns": cpu,
                                      "workingSetBytes": current, "peakWorkingSetBytes": peak}}
        first = {**frame(), "launchToFirstWindowOfferMs": 42.5}
        self.assertTrue(valid_process_samples({"first": first, "second": frame(cpu=11, current=100)}, 3))
        for bad in ({}, frame(pid=2), frame(cpu=9), frame(peak=140), frame(current=151),
                    frame(current=0), frame(cpu=True), frame(cpu=1 << 63), frame(peak=1 << 63),
                    {**frame(), "status": "fixture-not-reached"}, {"fixtureProcess": {"pid": 3, "error": "Win32Exception"}}):
            with self.subTest(bad=bad):
                self.assertFalse(valid_process_samples({"first": first, "second": bad}, 3))
        for stamp in (0, None, float("inf"), float("nan"), True):
            with self.subTest(stamp=stamp):
                self.assertFalse(valid_process_samples({"first": {**frame(), "launchToFirstWindowOfferMs": stamp}}, 3))
        self.assertFalse(valid_process_samples({}, 3))

    def test_each_surface_must_repeat_independently(self):
        result = self.settle(sample("a", "d"), sample("b", "d"), sample("b", "e"), sample("b", "e"))
        self.assertTrue(result["captureSettled"])
        self.assertEqual(len(result["captureSamples"]), 4)
        self.assertFalse(self.settle(*(sample(str(i)) for i in range(4)))["captureSettled"])

    def test_loss_of_geometry_or_ownership_fails(self):
        for change in ({"X": 1}, {"Height": 2}, {"fullClient": False}, {"independent": {}},
                       {"backing": {"status": "controlled-ownership-incomplete-after"}}, sample(desktop=None)):
            self.assertFalse(self.settle(sample(), {**sample(), **change})["captureSettled"])
        self.assertTrue(self.settle(sample(desktop=None), sample(desktop=None))["captureSettled"])
        self.assertTrue(self.settle(sample(desktop=None), sample(), sample())["captureSettled"])

    def test_dense_detail_requires_settled_surfaces_and_keeps_failed_blend(self):
        raw = bytes([12, 23, 34, 255])
        digest = hashlib.sha256(raw).hexdigest()
        with tempfile.TemporaryDirectory() as path:
            root, folder = Path(path), Path("views") / DENSE_SESSION
            for version in ("release", "candidate"):
                directory = root / version / folder
                directory.mkdir(parents=True)
                (directory / "owned-frame.bgra").write_bytes(raw)
            measurement = sample(digest, "same-physical-frame", different=1)
            settled = self.settle(measurement, measurement)
            record = compare(root, folder, settled, settled)
            self.assertTrue(record["capturesSettled"] and record["physicalPixelsEqual"] and record["compositorPixelsEqual"])
            self.assertFalse(record["bothBlendChecksExact"])
            self.assertNotIn("rowLayoutEqual", record)
            moving = {**settled, "captureSettled": False}
            self.assertFalse(compare(root, folder, settled, moving)["capturesSettled"])

    def test_stable_different_physical_pixels_still_fail_exact_comparison(self):
        raw = bytes([29, 7, 251, 255])
        digest = hashlib.sha256(raw).hexdigest()
        with tempfile.TemporaryDirectory() as path:
            root = Path(path)
            folder = Path("views") / SESSION_END
            results = []
            for version, desktop, different in (("release", "a", 1), ("candidate", "b", 0)):
                directory = root / version / folder
                directory.mkdir(parents=True)
                (directory / "owned-frame.bgra").write_bytes(raw)
                measurement = sample(digest, desktop, different)
                results.append({**self.settle(measurement, measurement), "rowLayout": {"id": "tail"}})
            record = compare(root, folder, *results)
            self.assertTrue(record["capturesSettled"] and record["rowLayoutEqual"] and record["compositorPixelsEqual"])
            self.assertFalse(record["physicalPixelsEqual"])
            self.assertFalse(record["bothBlendChecksExact"])
            results[1]["rowLayout"]["id"] = "other"
            self.assertFalse(compare(root, folder, *results)["rowLayoutEqual"])
            png = root / "owned" / "release.png"
            save_owned_png(root / "release" / folder, results[0], png)
            data = png.read_bytes()
            self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
            self.assertEqual(struct.unpack(">II", data[16:24]), (1, 1))
            length = struct.unpack(">I", data[33:37])[0]
            self.assertEqual(zlib.decompress(data[41:41 + length]), bytes([0, 251, 7, 29, 255]))
            (root / "release" / folder / "owned-frame.bgra").write_bytes(bytes(4))
            with self.assertRaises(RuntimeError):
                save_owned_png(root / "release" / folder, results[0], png)


class HostedNotch(unittest.TestCase):
    @staticmethod
    def _sample(pid=17):
        def surface(n):
            return dict(width=n, height=n, pbgra32=base64.b64encode(bytes(range(4 * n * n))).decode())

        pixels = base64.b64encode(bytes(range(27))).decode()
        samples = [dict(X=1, Y=2, Width=3, Height=3, DpiScaleX=1, DpiScaleY=1, wpf=surface(3),
                        bgr24=pixels, elapsed=i + 1, renderingTicks=t) for i, t in enumerate((None, 21, 30))]
        return dict(pid=pid, exit=0, frames=dict(pid=pid, architecture="Arm64", samples=samples,
                                                previousStart=surface(2), expectedEnd=surface(3),
                                                previousGearY=0.5, expectedGearY=2.25))

    def _compare(self, *results):
        with mock.patch.dict(os.environ, {"GITHUB_ACTIONS": "true"}, clear=True), \
                mock.patch.object(source_pair, "_notch_process", side_effect=results) as run:
            with tempfile.TemporaryDirectory() as temp:
                output = Path(temp) / "result.json"
                pair = source_pair._observe_notch(Path("root"), "clock", "arm64", {"retained": True}, output)
                self.assertTrue(json.loads(output.read_bytes())["retained"])
            self.assertEqual(run.call_args_list, [mock.call(Path("root") / role, "clock") for role in ("release", "candidate")])
            return pair

    def test_first_is_mandatory_even_when_both_apps_change_identically(self):
        self.assertTrue(self._compare(self._sample(), self._sample(22))["stableAndEqual"])
        a, b = self._sample(), self._sample(22)
        changed = base64.b64encode(bytes(range(26)) + b"x").decode()
        for result in (a, b):
            result["frames"]["samples"][0]["bgr24"] = changed
        pair = self._compare(a, b)
        self.assertTrue(pair["pairEqual"])
        self.assertFalse(pair["stableAndEqual"])
        self.assertEqual(pair["candidate"]["frames"]["samples"][0]["bgr24"], changed)
        checks = pair["candidate"]["comparison"]["checks"]
        self.assertFalse(checks["firstMatchesNext"])
        self.assertTrue(checks["nextMatchesLast"])

    def test_both_clients_repeating_the_old_smaller_layout_cannot_pass(self):
        a = self._sample()
        for frame in a["frames"]["samples"]:
            frame["bgr24"] = base64.b64encode(bytes(range(18)) + bytes(9)).decode()
        pair = self._compare(a, a.copy())
        self.assertTrue(pair["pairEqual"])
        self.assertFalse(pair["stableAndEqual"])
        self.assertFalse(pair["release"]["comparison"]["checks"]["endGearDrawn"])
        # A wrong size can also span the correct gear. Require every painted row,
        # with the original WPF and HWND hashes checked independently.
        a = self._sample()
        for frame in a["frames"]["samples"]:
            frame["bgr24"] = base64.b64encode(bytes(range(9)) + bytes(9) + bytes(range(9))).decode()
        pair = self._compare(a, a.copy())
        checks = pair["release"]["comparison"]["checks"]
        self.assertTrue(checks["endGearDrawn"])
        self.assertFalse(checks["sameDrawnRows"])
        self.assertFalse(pair["stableAndEqual"])

    def test_failure_in_second_process_preserves_first_sample_and_existing_results(self):
        first = self._sample()
        with tempfile.TemporaryDirectory() as temp, mock.patch.dict(os.environ, {"GITHUB_ACTIONS": "true"}, clear=True), \
                mock.patch.object(source_pair, "_notch_process", side_effect=[first, RuntimeError("interrupted")]):
            output = Path(temp) / "evidence.json"
            with self.assertRaisesRegex(RuntimeError, "interrupted"):
                source_pair._observe_notch(Path(temp), "clock", "arm64", {"views": {"existing": False}}, output)
            saved = json.loads(output.read_bytes())
            self.assertEqual(saved["views"], {"existing": False})
            self.assertFalse(saved["rightNotchFrames"]["stableAndEqual"])
            self.assertEqual(saved["rightNotchFrames"]["release"]["frames"], first["frames"])

    def test_full_frame_pair_and_process_identity(self):
        for key, value in (("pid", 9), ("architecture", "X64"), ("previousStart", {})):
            a = self._sample()
            a["frames"][key] = value
            self.assertFalse(self._compare(a, a.copy())["stableAndEqual"])
        for key, value in (("X", 8), ("Width", 0), ("DpiScaleY", 2), ("elapsed", 1), ("renderingTicks", 21),
                           ("bgr24", "bad"), ("bgr24", base64.b64encode(bytes(27)).decode()), ("wpf", {})):
            with self.subTest(key=key):
                a = self._sample()
                a["frames"]["samples"][2][key] = value
                self.assertFalse(self._compare(a, a.copy())["stableAndEqual"])
        b = self._sample(22)
        for item in b["frames"]["samples"]:
            item["bgr24"] = base64.b64encode(bytes(reversed(range(27)))).decode()
        self.assertFalse(self._compare(self._sample(), b)["pairEqual"])
        failed = self._sample()
        failed["exit"] = 1
        self.assertFalse(self._compare(failed, failed.copy())["stableAndEqual"])
        partial = self._sample()
        partial["frames"]["samples"] = partial["frames"]["samples"][:1]
        result = self._compare(partial, {"error": "TimeoutExpired"})
        self.assertFalse(result["stableAndEqual"])
        self.assertEqual(len(result["release"]["frames"]["samples"]), 1)
        self.assertEqual(len(result["release"]["comparison"]["printWindow"]), 1)
        self.assertIn("invalid", result["candidate"])

    def test_local_or_mixed_environment_never_launches_the_notch_process(self):
        for env in ({}, {"GITHUB_ACTIONS": "true", "CODERIM_ISOLATED_WPF_ROOT": "root"}):
            with mock.patch.dict(os.environ, env, clear=True), mock.patch.object(source_pair, "_notch_process") as launch:
                with self.assertRaises(SystemExit):
                    source_pair._observe_notch(Path("root"), "clock", "arm64", {}, Path("unused"))
                launch.assert_not_called()


class IsolatedSource(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.work = self.root / "release"
        self.probe = self.root / "probe/CodeRim.WindowCapture.dll"
        self.output = self.root / "summary.json"
        self.dotnet = self.root / "verified sdk/dotnet.exe"
        for item in (self.probe, self.work / "app/CodeRim.exe", self.dotnet):
            item.parent.mkdir(parents=True)
            item.touch()
        env = mock.patch.dict(os.environ, {"CODERIM_ISOLATED_WPF_ROOT": str(self.root),
                                          "DOTNET_ROOT": str(self.dotnet.parent)}, clear=True)
        env.start()
        self.addCleanup(env.stop)

    def test_hosted_and_local_require_separate_authorization(self):
        with mock.patch.object(source_pair, "run") as run:
            with self.assertRaises(SystemExit):
                source_pair.exercise(self.root, self.probe, self.output)
            for key in ("CI", "GITHUB_ACTIONS", "RUNNER_TEMP", "RUNNER_ENVIRONMENT", "CODERIM_ISOLATED_WPF_ROOT"):
                with self.subTest(key=key), mock.patch.dict(os.environ, {key: "untrusted"}):
                    with self.assertRaises(ValueError):
                        source_pair.exercise(self.root, self.probe, self.output, local=True)
            run.assert_not_called()

    def test_local_build_and_probe_reject_missing_or_relative_host_before_work(self):
        self.assertEqual(source_pair._dotnet(False), "dotnet")
        with mock.patch.object(source_pair.subprocess, "Popen") as launch:
            for value in (None, "", "relative", str(self.root / "missing")):
                with self.subTest(value=value):
                    if value is None:
                        del os.environ["DOTNET_ROOT"]
                    else:
                        os.environ["DOTNET_ROOT"] = value
                    with self.assertRaisesRegex(ValueError, "local .NET host"):
                        source_pair.prepare(self.root / "source", self.work, None, local=True)
                    with self.assertRaisesRegex(ValueError, "local .NET host"):
                        source_pair.exercise(self.root, self.probe, self.output, local=True)
            launch.assert_not_called()
        self.assertEqual(list(self.work.iterdir()), [self.work / "app"])

    def test_wrong_role_or_probe_never_launches(self):
        with mock.patch.object(source_pair.subprocess, "Popen") as launch:
            for role, probe in (("candidate", self.probe), ("release", self.root / "other.dll")):
                with self.assertRaises(ValueError):
                    source_pair.run(role, self.work, probe, local=True)
            launch.assert_not_called()

    def test_local_views_preserve_order_holds_and_process_checks(self):
        self.assertIsNone(self._mock_view_capture(1_000_000))

    def test_local_views_reject_zero_launch_duration(self):
        self.assertEqual(self._mock_view_capture(0), "RuntimeError")

    def _mock_view_capture(self, elapsed_ns):
        child = mock.Mock(pid=42)
        child.wait.return_value = 0
        child.poll.return_value = None
        child.wait.side_effect = lambda timeout: (child.poll.configure_mock(return_value=0) or 0)
        calls = []

        def launch(argv, **kwargs):
            self.assertEqual(argv[1:3], ["--smoke-test", "--capture"])
            output = Path(argv[3]).parent
            self.assertEqual(output, self.work / "views")
            for view in source_pair.VIEWS:
                (output / view / "account-compositor.ready").touch()
            for view in (SESSION_END, source_pair.SESSION_WIDE):
                (output / view / "row-layout.json").write_text("{}")
            self.assertEqual(kwargs["env"]["CODERIM_FIXTURE_SEED_CLOCK"], "seed")
            return child

        def capture(argv, **kwargs):
            directory = Path(argv[3])
            calls.append(directory.name)
            self.assertEqual(kwargs["timeout"], 90)
            self.assertEqual(argv[:3], [str(self.dotnet), str(self.probe), "42"])
            hold = {SESSION_END: ["--hold-session-list"], DENSE_SESSION: ["--hold-session-detail"]}
            self.assertEqual(argv[4:], ["release", *hold.get(directory.name, []), "--isolated-source"])
            frame = dict(sample(), status="compositor-owned-frame",
                         fixtureProcess=dict(pid=42, cpuTicks100ns=1, workingSetBytes=10, peakWorkingSetBytes=20))
            (directory / "account-compositor.json").write_text(json.dumps(frame))

        # The fake process can offer the first window within one tick on a coarse clock.
        ticks = (1_000_000_000, 1_000_000_000 + elapsed_ns)
        with mock.patch.object(source_pair.time, "monotonic_ns", side_effect=ticks) as clock, \
                mock.patch.object(source_pair.subprocess, "Popen", side_effect=launch) as app, \
                mock.patch.object(source_pair.subprocess, "run", side_effect=capture) as probe:
            receipts, error = source_pair.run("release", self.work, self.probe, "seed", local=True)
        self.assertEqual(clock.call_count, 2)
        self.assertEqual(receipts[source_pair.VIEWS[0]]["launchToFirstWindowOfferMs"], elapsed_ns / 1_000_000)
        self.assertEqual(list(receipts), list(source_pair.VIEWS))
        self.assertEqual(calls, [v for v in source_pair.VIEWS for _ in range(2 if v in (SESSION_END, DENSE_SESSION) else 1)])
        self.assertEqual(len(receipts), 25)
        temps = {Path(proc.call_args.kwargs["env"]["TEMP"]) for proc in (app, probe)}
        self.assertEqual(len(temps), 2)
        self.assertTrue(all(path.is_dir() and path.is_relative_to(self.work) for path in temps))
        return error

    def test_local_failure_redacts_errors_and_bounds_cleanup(self):
        child = mock.Mock(pid=42)
        child.poll.return_value = None

        def launch(argv, **kwargs):
            entry = Path(argv[-1])
            (entry.parent / "account-compositor.ready").touch()
            entry.with_suffix(".error.txt").write_text("private fixture error")
            return child

        with mock.patch.object(source_pair.subprocess, "Popen", side_effect=launch), \
                mock.patch.object(source_pair.subprocess, "run", side_effect=OSError(str(self.root))):
            receipts, error = source_pair.run("release", self.work, self.probe, local=True)
        self.assertEqual(error, "OSError")
        self.assertEqual(receipts["account"]["status"], "fixture-not-reached")
        child.kill.assert_called_once()
        child.wait.assert_called_once_with(timeout=10)


if __name__ == "__main__":
    unittest.main()
