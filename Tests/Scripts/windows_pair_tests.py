"""Disconnected source comparison contracts. No Windows desktop, SDK or network required."""

import os
import json
from pathlib import Path, PureWindowsPath
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch


KIT = Path(__file__).resolve().parents[2] / "Scripts/rust_migration/release_checks"
sys.path.insert(0, str(KIT))
try:
    import windows_pair as pair
finally:
    sys.path.pop(0)


class SourcePairs(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name).resolve()
        self.feed = self.folder / "feed"
        self.feed.mkdir()
        self.env = dict(PATH=os.environ["PATH"], HOME=str(self.folder), GIT_CONFIG_NOSYSTEM="1",
                        GIT_CONFIG_GLOBAL=os.devnull, GIT_AUTHOR_NAME="Tests", GIT_COMMITTER_NAME="Tests",
                        GIT_AUTHOR_EMAIL="tests@example.invalid", GIT_COMMITTER_EMAIL="tests@example.invalid")
        if "SystemRoot" in os.environ:
            self.env["SystemRoot"] = os.environ["SystemRoot"]

    def git(self, *args, data=None):
        return subprocess.check_output(["git", *args], cwd=self.folder, env=self.env, input=data,
                                       stderr=subprocess.DEVNULL).strip().decode()

    def test_pinned_git_content_excludes_dirty_sources_and_untracked_files(self):
        self.git("init", "-q", "--object-format=sha1")
        names = ["Windows/Directory.Build.props", "Windows/src/CodeRim.Windows/CodeRim.Windows.csproj",
                 pair.CAPTURE + "/source_pair.py", pair.CAPTURE + "/Program.cs", "Rust/THIRD-PARTY-NOTICES.txt"]
        for name in names + ["personal.txt"]:
            path = self.folder / name
            path.parent.mkdir(exist_ok=True, parents=True)
            path.write_bytes(b"tracked\0")
        self.git("add", "--", *names, "personal.txt")
        self.git("commit", "-qm", "Synthetic source tree")
        head = self.git("rev-parse", "HEAD")
        (self.folder / names[1]).write_bytes(b"dirty")
        (self.folder / "Windows/src/ignored.dll").touch()
        dest = self.folder / "snapshot"
        checksum = pair._snapshot("git", self.folder, head, dest, self.env)
        self.assertEqual(checksum, pair._tree(dest))
        self.assertEqual({p.relative_to(dest).as_posix(): p.read_bytes() for p in dest.rglob("*") if p.is_file()},
                         {name: b"tracked\0" for name in names})
        for rev in ("HEAD", "0" * 40):
            with self.assertRaises(ValueError):
                pair._snapshot("git", self.folder, rev, self.folder / "wrong", self.env)
        oid = self.git("hash-object", "-w", "--stdin", data=b"../../elsewhere")
        self.git("update-index", "--add", "--cacheinfo", "120000," + oid + ",Windows/src/link")
        self.git("commit", "-qm", "Unexpected symlink")
        with self.assertRaises(ValueError):
            pair._snapshot("git", self.folder, self.git("rev-parse", "HEAD"), self.folder / "links", self.env)
        self.assertFalse((self.folder / "links").exists())

    def test_special_paths_and_windows_aliases_are_rejected_before_writing(self):
        for name in ("../outside", "Windows/src/../file", "Windows/src/Lpt1.log", "Windows/src/AUX",
                     "Windows/src/dir./file", "Windows/src/a:b", "Windows/src/x\\y", "Windows/src/obj/a"):
            record = ("100644 blob " + "1" * 40 + "\t" + name + "\0").encode()
            with (self.subTest(name=name), patch.object(pair.subprocess, "check_output",
                                                      side_effect=[b"commit\n", record]),
                  self.assertRaisesRegex(ValueError, "Unexpected source tree entry")):
                pair._snapshot("git", self.folder, pair.win.PUBLIC, self.folder / "dest", {})
        self.assertFalse((self.folder / "dest").exists())

    def test_fixed_feed_and_restricted_environment(self):
        pkg = self.feed / "test.nupkg"
        pkg.write_bytes(b"reviewed")
        known = pair._tree(self.feed)
        sdk = self.folder / "net/dotnet.exe"
        with (patch.dict(os.environ, {"SystemRoot": "C:\\Windows", "GITHUB_TOKEN": "example",
                                     "CODEX_HOME": "private", "NUGET_PLUGIN_PATHS": "private"}),
              patch.object(pair, "FEED", known)):
            root = self.folder / "isolated"
            root.mkdir()
            env = pair._configure(root, sdk, self.feed, pair.win._environment(root / "home"))
            self.assertEqual(env["CODERIM_ISOLATED_WPF_ROOT"], str(root))
            self.assertEqual(env["NUGET_PACKAGES"], str(root / "packages"))
            self.assertTrue(Path(env["CODEX_HOME"]).is_relative_to(root))
            self.assertNotIn("GITHUB_TOKEN", env)
            self.assertNotIn("NUGET_PLUGIN_PATHS", env)
            config = Path(env["RestoreConfigFile"]).read_text()
            self.assertIn("<clear/>", config)
            self.assertNotIn("https:", config)
            self.assertEqual(known, pair._tree(root / "offline"))
            pkg.write_bytes(b"changed")
            for index, extra in enumerate((False, True)):
                if extra:
                    (self.feed / "another.config").touch()
                folder = self.folder / str(index)
                folder.mkdir()
                with self.assertRaises(ValueError):
                    pair._configure(folder, sdk, self.feed, pair.win._environment(folder / "home"))

    def test_tray_uses_only_the_pinned_feed_and_rejects_a_different_package_before_build(self):
        pkg = self.feed / "test.nupkg"
        pkg.write_bytes(b"reviewed")
        digest = pair._tree(self.feed)
        public = self.folder / "public"
        project = public / "Windows/src/CodeRim.Windows/CodeRim.Windows.csproj"
        tool = self.folder / "Scripts/rust_migration/windows-tray-menu/check.py"
        for item in (project, tool):
            item.parent.mkdir(parents=True)
            item.touch()
        sdk = self.folder / "sdk/dotnet.exe"
        args = SimpleNamespace(reference_source=public)
        approved = {"SystemRoot": r"C:\Windows", "CODERIM_TRAY_FEED": str(self.feed),
                    "NUGET_PACKAGES": "personal", "RestoreConfigFile": "personal"}
        with (patch.dict(os.environ, approved, clear=True), patch.object(pair, "FEED", digest),
              patch.object(pair, "_fixed", side_effect=lambda path: path == self.feed),
              patch.object(pair.win.shutil, "which", side_effect=lambda name: str(sdk) if name == "dotnet" else "git"),
              patch.object(pair.win, "_machine", return_value=0x8664),
              patch.object(pair.win, "_revision", side_effect=[pair.win.PUBLIC, "b" * 40] * 2),
              patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, stdout=b"10.0.401")) as run):
            receipt = {key: {side: [{}] * 5 for side in ("rust", "public")}
                       for key in ("samples", "shell", "createAfterHistory")}
            (self.folder / "tray.json").write_text(json.dumps(dict(receipt, completed=True, stage="complete")))
            work = self.folder / "fresh"
            outcome = pair.win._tray(args, self.folder, self.folder / "stub.dll", work, self.folder, 0x8664)
            self.assertEqual(outcome["status"], "PASS")
            self.assertEqual(run.call_args.args[0][2], tool)
            env = run.call_args.kwargs["env"]
            self.assertEqual(env["NUGET_PACKAGES"], str(work / "packages"))
            self.assertEqual(env["RestoreConfigFile"], str(work / "NuGet.Config"))
            self.assertEqual(pair._tree(work / "offline"), digest)
            self.assertNotIn("CODERIM_ISOLATED_WPF_ROOT", env)
            pkg.write_bytes(b"changed")
            run.reset_mock()
            failed = pair.win._tray(args, self.folder, self.folder / "stub.dll", self.folder / "other",
                                    self.folder, 0x8664)
            self.assertEqual(failed["status"], "FAIL")
            self.assertEqual(run.call_count, 1)
            self.assertEqual(run.call_args.args[0][1], "--list-sdks")

    def test_refuse_linked_feed_or_capture(self):
        path = self.feed / "link"
        try:
            path.symlink_to(self.folder, target_is_directory=True)
        except OSError:
            # Standard Windows users may lack symlink privileges. Exercise
            # the equivalent reparse-point rejection directly.
            with (patch.object(Path, "lstat", return_value=SimpleNamespace(
                    st_mode=0o100644, st_file_attributes=0x400)), self.assertRaises(ValueError)):
                pair.win._plain(path)
            return
        with self.assertRaises(ValueError):
            pair._tree(self.feed)

    def test_reject_unc_mapped_and_reparse_ancestors_before_descending(self):
        drive = SimpleNamespace(kernel32=SimpleNamespace(GetDriveTypeW=lambda root: 4 if root.startswith("M") else 3))
        with (patch.object(pair.ctypes, "windll", drive, create=True),
              patch.object(pair.win, "_plain", side_effect=[None, ValueError("junction")]) as inspect):
            for name in (r"\\server\share\ref", r"M:\repo", r"C:\..\candidate", r"C:dir"):
                self.assertFalse(pair._fixed(PureWindowsPath(name)))
            inspect.assert_not_called()
            with self.assertRaisesRegex(ValueError, "junction"):
                pair._fixed(PureWindowsPath(r"C:\link\ref"))
            self.assertEqual(inspect.call_count, 2)

    def test_preflight_checks_offline_before_any_package_or_output(self):
        files = [self.folder / path for path in ("repo", "reference", "candidate", "output")]
        args = SimpleNamespace(repo=files[0], reference=files[1], candidate=files[2], output=files[3],
                               wpf_only=("1" * 40, self.feed))
        with (patch.dict(os.environ, {"TEMP": str(self.folder)}),
              patch.object(pair, "_local_session", return_value=True),
              patch.object(pair.win, "_environment", return_value={}),
              patch.object(pair, "_fixed", return_value=True) as fixed,
              patch.object(pair, "_offline", return_value=False) as offline):
            with self.assertRaises(ValueError):
                pair.preflight(args)
            fixed.assert_called_once_with(self.folder)
            offline.return_value = True
            self.assertEqual(pair.preflight(args), self.folder)
            self.assertEqual([call.args[0] for call in fixed.call_args_list],
                             [self.folder] * 2 + files[:3] + [self.feed, files[3]])
        self.assertFalse(any(p.exists() for p in files))

    def test_pinned_tool_locations_ignore_current_directory_and_path(self):
        for name in ("Git/cmd/git.exe", "dotnet/dotnet.exe"):
            path = self.folder / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        with (patch.dict(os.environ, {"ProgramFiles": str(self.folder), "PATH": "bad"}),
              patch.object(pair, "_fixed", return_value=True)):
            self.assertEqual(pair._tools(), (self.folder / "Git/cmd/git.exe", self.folder / "dotnet/dotnet.exe"))
            (self.folder / "dotnet/dotnet.exe").unlink()
            with self.assertRaises(ValueError):
                pair._tools()

    def test_online_low_trust_or_missing_sdk_never_builds(self):
        args = SimpleNamespace(platform="windows-arm64", wpf_only=("1" * 40, self.feed))
        for i, (console, sdk) in enumerate(((False, "dotnet"), (True, None), (True, "dotnet"))):
            report = dict(checks=[])
            with (patch.object(pair, "_local_session", return_value=console),
                  patch.object(pair, "_fixed", return_value=True),
                  patch.object(pair, "_tools", return_value=("git", sdk)),
                  patch.object(pair.win, "_machine", return_value=0xAA64),
                  patch.object(pair.win, "_plain", side_effect=lambda p: p),
                  patch.object(pair.win, "_environment", return_value={}),
                  patch.object(pair, "_offline", return_value=False) as offline,
                  patch.object(pair, "_configure") as configure,
                  patch.object(pair.subprocess, "run") as child):
                pair.run(args, self.folder, self.folder / str(i), None, None, report, self.folder)
                self.assertEqual(report["checks"][0]["status"], "BLOCKED")
                self.assertEqual(offline.called, bool(console and sdk))
                configure.assert_not_called()
                child.assert_not_called()

    def test_child_rechecks_sources_and_bridge_before_loading_code(self):
        root = Path.cwd()
        with (patch.object(pair, "_local_session", return_value=True), patch.object(pair, "_fixed", return_value=True),
              patch.dict(os.environ, {"CODERIM_ISOLATED_WPF_ROOT": str(root)}),
              patch.object(pair.win, "_receipt", return_value={"bridge": "expected", "platform": "windows-x64"}),
              patch.object(pair, "_offline", return_value=True),
              patch.object(pair.win, "_clean_desktop", return_value=True),
              patch.object(pair.win, "_plain", side_effect=lambda p: p),
              patch.object(pair.win, "_sha", return_value="changed"),
              patch.object(pair.runpy, "run_path") as driver, self.assertRaises(ValueError)):
            pair._build_and_compare()
        driver.assert_not_called()

    def test_launch_without_isolation_never_runs_a_build(self):
        env = dict(self.env, CI="true")
        proc = subprocess.run([sys.executable, "-IB", KIT / "windows_pair.py"], env=env,
                              cwd=self.folder, capture_output=True, timeout=20)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn(b"Expected a physical WPF workspace", proc.stderr)
        self.assertEqual(list(self.folder.iterdir()), [self.feed])

    def test_child_failure_is_visible_and_preserves_a_partial_account_receipt(self):
        root = self.folder / "case"
        args = SimpleNamespace(platform="windows-x64", wpf_only=("1" * 40, self.feed))
        report = dict(checks=[])
        bridge = self.folder / pair.win.BRIDGE
        bridge.write_bytes(b"bridge")

        def compare(command, **kwargs):
            self.assertEqual(command[:2], [sys.executable, "-IB"])
            self.assertEqual(kwargs["cwd"], root)
            self.assertIs(kwargs["stdout"], subprocess.DEVNULL)
            self.assertIs(kwargs["stderr"], subprocess.DEVNULL)
            (root / "built.json").write_text(json.dumps({k: "1" * 64 for k in pair.BUILT}))
            (root / "capture/pairs.json").write_text(json.dumps(
                {"release": {"fixtureProcess": {"pid": 42, "cpuTicks100ns": 32}}, "accountMetricsEqual": False}))
            return SimpleNamespace(returncode=1)

        with (patch.object(pair, "_local_session", return_value=True),
              patch.object(pair, "_fixed", return_value=True),
              patch.object(pair, "_tools", return_value=(bridge, bridge)),
              patch.object(pair.win, "_machine", return_value=0x8664),
              patch.object(pair.win, "_plain", side_effect=lambda p: p),
              patch.object(pair.win, "_environment", return_value={}),
              patch.object(pair, "_offline", return_value=True),
              patch.object(pair, "_configure"), patch.object(pair, "_snapshot", return_value="1" * 64),
              patch.object(pair.subprocess, "check_output", return_value=b"10.0.401"),
              patch.object(pair.subprocess, "run", side_effect=compare)):
            pair.run(args, self.folder, root, bridge, pair.win._sha(bridge), report, self.folder)
        self.assertEqual(report["checks"][0]["status"], "FAIL")
        self.assertEqual(report["wpfInputs"]["candidateRevision"], args.wpf_only[0])
        doc = json.loads((self.folder / "pairs.json").read_bytes())
        self.assertEqual(doc["release"]["fixtureProcess"], {"cpuTicks100ns": 32})
        self.assertFalse(list(self.folder.glob("*/*.png")))

    def test_an_incomplete_pair_or_missing_png_cannot_pass(self):
        def frame():
            return dict(sameMappedClient=True, physicalPixelsCompared=True, physicalPixelsEqual=True,
                        compositorPixelsEqual=True, bothBlendChecksExact=True,
                        release=dict(fullClient=True), candidate=dict(fullClient=True))
        doc = dict(**frame(), views={str(i): frame() for i in range(25)}, accountMetricsEqual=True,
                   fixtureErrors={"accountRelease": None})
        self.assertTrue(pair._complete(doc))
        doc["views"]["0"]["physicalPixelsEqual"] = None
        self.assertFalse(pair._complete(doc))
        doc["views"]["0"] = frame()
        doc["views"]["2"]["candidate"]["fullClient"] = False
        self.assertFalse(pair._complete(doc))
        doc["views"].pop("2")
        self.assertFalse(pair._complete(doc))
        with self.assertRaises((ValueError, KeyError)):
            pair._export(self.feed, doc, self.folder / "out")
        self.assertFalse((self.folder / "out").exists())


if __name__ == "__main__":
    unittest.main()
