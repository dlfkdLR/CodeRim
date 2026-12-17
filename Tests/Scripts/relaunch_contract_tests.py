"""Offline process lifetime tests for the disposable macOS contract probes."""
import os
from pathlib import Path
import runpy
import signal
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, call, patch

ROOT = Path(__file__).resolve().parents[2] / "Scripts/rust_migration"


class RelaunchContractTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.driver = self.root / "driver"
        self.driver.write_bytes(b"fixture")
        self.folder = self.root / "trial"
        self.process = Mock()
        self.process.poll.return_value = None
        self.restart = runpy.run_path(str(ROOT / "restart-contract/check.py"))
        self.rename = runpy.run_path(str(ROOT / "rename-contract/check.py"))
        self.enterContext(patch.object(subprocess, "Popen", return_value=self.process))
        self.enterContext(patch.object(subprocess, "run"))  # no codesign or external programs

    def test_missing_helper_stops_parent_before_propagating_error(self):
        failure = RuntimeError("Timed out waiting for helper")
        exercise = self.rename["exercise"]
        with patch.dict(exercise.__globals__, wait_record=Mock(side_effect=failure)):
            with self.assertRaisesRegex(RuntimeError, "Timed out waiting for helper"):
                exercise(self.folder, self.driver, None, "public", "delay")
        self.process.kill.assert_called_once_with()
        self.process.wait.assert_called_once_with(timeout=5)

    def test_rename_deadline_timeout_stays_a_failure(self):
        self.process.wait.side_effect = [subprocess.TimeoutExpired("probe", 80), -9]
        with self.assertRaises(subprocess.TimeoutExpired):
            self.rename["exercise"](self.folder, self.driver, self.driver, "rust", "deadline")
        self.assertEqual(self.process.wait.call_args_list, [call(timeout=80), call(timeout=5)])
        self.process.kill.assert_called_once_with()

    def test_recovery_timeout_reaps_probe_after_sampling(self):
        self.process.communicate.side_effect = subprocess.TimeoutExpired("alert", 45)
        samples = {}
        check = self.restart["check_recovery"]
        with patch.dict(check.__globals__, build_driver=Mock(), recovery_bundle=Mock(),
                        main_thread_sample=Mock(return_value=["main frame"])):
            with self.assertRaises(subprocess.TimeoutExpired):
                check(self.root, "", None, "x86_64", False, samples, b"", None)
        self.assertEqual(samples, {"published": ["main frame"]})
        self.process.communicate.assert_called_once_with(timeout=45)
        self.process.stdout.close.assert_called_once_with()
        self.process.kill.assert_called_once_with()
        self.process.wait.assert_called_once_with(timeout=5)

    def test_completed_probe_is_never_signalled(self):
        self.process.poll.return_value = 0
        with self.restart["recovery_probe"](["probe"], {}) as probe:
            self.assertIs(probe, self.process)
        self.process.stdout.close.assert_called_once_with()
        self.process.kill.assert_not_called()
        self.process.wait.assert_not_called()

    def check_failed_launch(self, lookup):
        exercise = self.restart["exercise"]
        with patch.dict(exercise.__globals__, fixture_pid=lookup,
                        wait_file=Mock(side_effect=RuntimeError("missing ready"))):
            exercise(self.folder, "trial", self.driver, None, "x86_64", .7)

    @patch.object(os, "kill")
    def test_launcher_exits_first(self, kill):
        self.process.poll.return_value = 1
        with self.assertRaisesRegex(RuntimeError, "missing ready"):
            self.check_failed_launch(Mock(return_value=42))
        kill.assert_called_once_with(42, signal.SIGKILL)
        self.process.kill.assert_not_called()

    @patch.object(os, "kill")
    def test_ready_arrives_while_reaping_launcher(self, kill):
        self.process.wait.side_effect = [subprocess.TimeoutExpired("open", 5), -9]
        with self.assertRaisesRegex(RuntimeError, "missing ready"):
            self.check_failed_launch(Mock(side_effect=[None, 42]))
        self.assertEqual(self.process.wait.call_args_list, [call(timeout=5)] * 2)
        self.process.kill.assert_called_once_with()
        kill.assert_called_once_with(42, signal.SIGKILL)

    @patch.object(os, "kill")
    def test_identity_mismatch_still_reaps_launcher(self, kill):
        with self.assertRaisesRegex(RuntimeError, "different executable"):
            self.check_failed_launch(Mock(side_effect=RuntimeError("different executable")))
        self.process.wait.assert_called_once_with(timeout=5)
        kill.assert_not_called()

    def test_invalid_pids_are_rejected_before_native_lookup(self):
        for pid in (-1, 0, 1, 2**31, 2**32 + 42):
            with self.subTest(pid=pid):
                (self.root / "ready").write_text(str(pid))
                with self.assertRaisesRegex(ValueError, "Invalid fixture PID"):
                    self.restart["fixture_pid"](self.root, self.driver)


if __name__ == "__main__":
    unittest.main()
