#!/usr/bin/env python3
"""Check rewrite scope and CI safeguards independently of the Rust toolchain."""
from pathlib import Path
from threading import Event
from html import unescape
import json
import re
import subprocess
import sys
import tempfile
import plistlib
import unittest
from unittest.mock import patch
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "Scripts"))
from validate_docs import anchors, provider_ids, without_fences
from verify_rust import test_scope, verify_counts, verify_dependencies
sys.path.insert(0, str(ROOT / "rust/apple"))
import ios
import macos
from phone_signing import IDENTITY, DevelopmentPush, validate_relay


def document(name):
    return (ROOT / "Documentation/RustRewrite" / (name + ".md")).read_text(encoding="utf-8")


class PackagedAppKitTests(unittest.TestCase):
    def test_smoke_failure_is_fatal(self):
        with patch.object(macos.subprocess, "Popen") as start:
            process = start.return_value.__enter__.return_value
            process.wait.return_value = 7
            with self.assertRaises(subprocess.CalledProcessError) as error:
                macos.smoke_appkit("desktop", {}, Path("."))
            self.assertEqual(error.exception.returncode, 7)
            start.assert_called_once_with(["desktop", "--self-test"], env={})

    def test_failed_diagnostics_still_stop_and_fail_only_the_timed_out_process(self):
        with (patch.dict(macos.os.environ, {"GITHUB_ACTIONS": "true"}),
              patch.object(macos.subprocess, "Popen") as start,
              patch.object(macos, "run", side_effect=OSError("sample unavailable")) as sample,
              patch.object(macos.sys, "stderr")):
            process = start.return_value.__enter__.return_value
            process.wait.side_effect = subprocess.TimeoutExpired("desktop", 600)
            process.poll.return_value = None
            with self.assertRaises(subprocess.TimeoutExpired):
                macos.smoke_appkit("desktop", {}, Path("."))
            self.assertEqual(sample.call_args.args[:2], ("/usr/bin/sample", process.pid))
            process.kill.assert_called_once_with()


class SimulatorTests(unittest.TestCase):
    def simulate(self, boot_errors, test_error=None, build_error=None):
        runtimes = json.dumps({"runtimes": [
            {"name": "iOS 26", "isAvailable": True, "version": "26.5", "identifier": "runtime"},
        ]})
        events = []
        building, booting = Event(), Event()

        def prepare():
            building.set()
            self.assertTrue(booting.wait(5), "Build waited for the simulator")
            if build_error:
                raise build_error
            return ["xcodebuild"]

        def command(*args, **kwargs):
            action, uid = args[2:4]
            events.append((action, uid))
            if action == "bootstatus":
                booting.set()
                self.assertTrue(building.wait(5), "Simulator waited for the build")
                self.assertEqual(args[4:], ("-b",))
                self.assertGreater(kwargs["timeout"], 240)
                if boot_errors:
                    raise boot_errors.pop(0)

        def tests(root, xcode, only, uid):
            self.assertEqual(xcode, ["xcodebuild"])
            events.append(("tests", uid))
            if test_error:
                raise test_error

        self.events = events
        with (tempfile.TemporaryDirectory() as root,
              patch.object(ios, "read", side_effect=[runtimes, "A", "B"]),
              patch.object(ios, "run", side_effect=command),
              patch.object(ios.subprocess, "run", side_effect=lambda args, **kw: command(*args)),
              patch.object(ios, "run_suites", side_effect=tests),
              patch("builtins.print")):
            ios.test(Path(root), prepare, None)

    def test_concurrent_build_failure_cleans_up_without_starting_xctest(self):
        with self.assertRaisesRegex(RuntimeError, "build failed"):
            self.simulate([], build_error=RuntimeError("build failed"))
        self.assertEqual(self.events, [("bootstatus", "A"), ("shutdown", "A"), ("delete", "A")])

    def test_boot_timeout_replaces_only_the_disposable_device(self):
        self.simulate([subprocess.TimeoutExpired("bootstatus", 480)])
        self.assertEqual(self.events, [
            ("bootstatus", "A"), ("shutdown", "A"), ("delete", "A"),
            ("bootstatus", "B"), ("tests", "B"), ("shutdown", "B"), ("delete", "B"),
        ])

    def test_two_failed_boots_are_fatal(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.simulate([subprocess.CalledProcessError(1, "bootstatus") for _ in range(2)])
        self.assertEqual(self.events, [(step, uid) for uid in ("A", "B")
                                       for step in ("bootstatus", "shutdown", "delete")])

    def test_xctest_failure_cannot_trigger_boot_retry(self):
        with self.assertRaises(subprocess.TimeoutExpired):
            self.simulate([], test_error=subprocess.TimeoutExpired("xcodebuild", 650))
        self.assertEqual(self.events, [("bootstatus", "A"), ("tests", "A"),
                                       ("shutdown", "A"), ("delete", "A")])


class ValidationTests(unittest.TestCase):
    def test_pr_jobs_cover_every_workspace_package_once(self):
        for part in (None, "all"):
            self.assertEqual(test_scope(part), ["--workspace"])
        app = test_scope("app")
        data = test_scope("data")
        self.assertEqual(app[0], "--workspace")
        self.assertEqual(data[::2], ["-p", "-p"])
        self.assertEqual(app[1::2], ["--exclude", "--exclude"])
        self.assertCountEqual(data[1::2], ["coderim-storage", "coderim-migration"])
        self.assertCountEqual(app[2::2], data[1::2])

    def test_rewrite_and_build_guides(self):
        # These implementation guides and evidence tables are intentionally
        # outside the public site's translation pairs.
        guides = list((ROOT / "Documentation/RustRewrite").rglob("*.md"))
        guides.extend([ROOT / "rust/README.md", ROOT / "docs/rust-preview.md",
                       ROOT / "docs/ko/rust-preview.md"])
        for folder in ("apps", "apple", "crates", "platform", "compat", "xtask"):
            guides.extend((ROOT / "rust" / folder).rglob("*.md"))
        fragments = {}
        problems = []
        for path in sorted(guides):
            relative = path.relative_to(ROOT)
            if {"target", "node_modules", "obj", "dist"} & set(relative.parts):
                continue
            if path.name.endswith("-LICENSE.md"):
                continue
            content = without_fences(path.read_text(encoding="utf-8"))
            if "\ufffd" in content:
                problems.append(f"{relative}: invalid UTF-8 text")
            width = None
            for number, line in enumerate(content.splitlines(), 1):
                if not line.startswith("|"):
                    width = None
                    continue
                columns = len(re.findall(r'(?<!\\)\|', line))
                if width is not None and width != columns:
                    problems.append(f"{relative}:{number}: inconsistent Markdown table")
                width = columns
            for link in re.findall(r'\]\((<[^>]+>|[^\s)]+)(?:\s+["\x27][^"\x27]*["\x27])?\)', content):
                url = urlsplit(link.strip("<>"))
                if url.scheme or url.netloc:
                    continue
                target = (path.parent / unquote(url.path)).resolve() if url.path else path
                if ROOT not in (target, *target.parents) or not target.exists():
                    problems.append(f"{relative}: unknown local target {link}")
                elif target.suffix.lower() == ".md" and url.fragment:
                    if target not in fragments:
                        fragments[target] = anchors(target.read_text(encoding="utf-8"))
                    if unquote(url.fragment) not in fragments[target]:
                        problems.append(f"{relative}: unknown anchor {link}")
        self.assertFalse(problems, "\n" + "\n".join(problems))

    def test_test_runner_must_have_positive_tests(self):
        for output in ["", "test result: ok. 0 passed; 0 failed; 0 ignored;",
                       "test result: ok. 2 passed; 0 failed; 1 ignored;", "error",
                       "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out",
                       "test result: ok. 1 passed; 0 failed; 0 ignored;\ntest result: FAILED. 1 failed"]:
            with self.assertRaises(ValueError):
                verify_counts(output)
        self.assertEqual(verify_counts("test result: ok. 2 passed; 0 failed; 0 ignored;"), 2)

    def test_preview_apns_is_bound_to_the_development_app_only(self):
        config = ROOT / "rust/apps/relay/wrangler.toml"
        self.assertEqual(IDENTITY, validate_relay(config))
        team = "ABCD123456"
        app = "00000000-0000-0000-0000-000000000001"
        live = "00000000-0000-0000-0000-000000000002"
        for args in [("", app, live), (team, "automatic", live), (team, app, app)]:
            with self.assertRaises(ValueError):
                DevelopmentPush(*args)
        settings = DevelopmentPush(team, app, live)
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            source = config.read_text(encoding="utf-8")
            for value in [source.replace(IDENTITY, "dev.coderim.mobile"),
                          source.replace("sandbox", "production"), source + source]:
                (root / "bad.toml").write_text(value, encoding="utf-8")
                with self.assertRaises(ValueError):
                    validate_relay(root / "bad.toml")
            original = settings.options(root, extension=False)
            other = settings.options(root, extension=True)
            self.assertEqual(plistlib.loads(Path(original["CODE_SIGN_ENTITLEMENTS"]).read_bytes()),
                             {"aps-environment": "development"})
            self.assertNotIn("CODE_SIGN_ENTITLEMENTS", other)
            self.assertEqual(other["PROVISIONING_PROFILE_SPECIFIER[sdk=iphoneos*]"], live)
            self.assertIn("CODERIM_HAS_PUSH", original["SWIFT_ACTIVE_COMPILATION_CONDITIONS[sdk=iphoneos*]"])
        claims = {"com.apple.developer.team-identifier": team, "application-identifier": team + "." + IDENTITY,
                  "get-task-allow": True, "aps-environment": "development"}
        settings.verify_entitlements(claims, extension=False)
        for change in ({"get-task-allow": False}, {"aps-environment": "production"},
                       {"application-identifier": team + ".dev.coderim.mobile"}):
            with self.assertRaises(ValueError):
                settings.verify_entitlements({**claims, **change}, extension=False)
        claims.pop("aps-environment")
        claims["application-identifier"] += ".live"
        settings.verify_entitlements(claims, extension=True)

    def test_isolation(self):
        for name, dependency in [("domain", "rusqlite"), ("ingest", "coderim-windows"),
                                 ("cli", "coderim-providers")]:
            with self.assertRaises(ValueError):
                verify_dependencies([{"name": "coderim-" + name,
                                      "dependencies": [{"name": dependency, "kind": None}]}])

    def test_coverage(self):
        plan, coverage = document("plan"), document("coverage")
        phases = [(i, m) for m, ids in re.findall(r'^\| (M\d) \| ([^|]+) \| \d+ \|', plan, re.M)
                  for i in ids.split(", ")]
        features = re.findall(r'^\| ([A-Z]+\d\d) \|', document("features"), re.M)
        rows = re.findall(r'^\| ([A-Z]+\d\d) \| [^|]+ \| [^|]+ \| (M\d) \|', coverage, re.M)
        self.assertCountEqual(phases, rows)
        self.assertCountEqual(features, [i for i, _ in rows])
        self.assertEqual((len(rows), len(set(features))), (74, 74))
        changes = re.findall(r'^\| ([IRF]\d) ([^|]+) \| ([^|]+) \|', plan, re.M)
        self.assertCountEqual(changes, re.findall(r'^\| ([IRF]\d) \| ([^|]+) \| ([^|]+) \|', coverage, re.M))
        self.assertEqual({i for i, _, _ in changes},
                         {f"{k}{n+1}" for k, count in [("I", 6), ("R", 4), ("F", 5)] for n in range(count)})

    def test_providers(self):
        rows = re.findall(r'^\| \x60([^\x60]+)\x60 \| [^|]+ \| ([A-F]) \|', document("coverage"), re.M)
        batches = [(i, b) for b, items in re.findall(
            r'^\| ([A-F]) · M[^|]+\| \d+ \| ([^|]+) \|', document("plan"), re.M)
                   for i in re.findall(r'\x60([^\x60]+)\x60', items)]
        self.assertCountEqual(rows, batches)
        ids = [i for i, _ in rows]
        self.assertEqual((len(ids), len(set(ids))), (70, 70))
        self.assertCountEqual(ids, re.findall(r'^\| \x60([^\x60]+)\x60 \|', document("providers"), re.M))
        self.assertCountEqual(ids, provider_ids((ROOT / "Sources/CodeRimShared/CompanionProviderID.swift")
                                                .read_text(encoding="utf-8")))
        win = ROOT / "Windows/src/CodeRim.Core/Resources/providers.json"
        self.assertCountEqual(ids, [s["id"] for s in json.loads(win.read_text(encoding="utf-8"))])

        catalogue = ROOT / "rust/crates/contracts/resources/providers.json"
        services = json.loads(catalogue.read_text(encoding="utf-8"))
        self.assertCountEqual(ids, [s["id"] for s in services])
        self.assertEqual({"azureopenai", "doubao", "bedrock"}, {s["id"] for s in services if s["paid"]})
        docs = (ROOT / "docs/translations.json").read_text(encoding="utf-8")
        self.assertCountEqual(ids, re.findall(r'"docs/providers/([a-z0-9-]+).md":', docs))
        web = (ROOT / "website/preview-providers.json").read_text(encoding="utf-8")
        preview = json.loads(web)
        self.assertCountEqual(ids, [s["id"] for s in preview["providers"]])
        display = {"opencode-zen": "OpenCode Zen", "gemini-cli": "Gemini CLI"}
        rust = {s["id"]: s for s in services}
        labels = json.loads((ROOT / "rust/crates/contracts/resources/connection-fields.json").read_text(encoding="utf-8"))
        self.assertEqual(preview["labels"], labels)
        aliases = {
            ("bedrock", "api_key"): "secret_access_key",
            ("doubao", "api_key"): "secret_access_key",
            ("windsurf", "token"): "windsurf_account",
        }
        captions = {item["id"]: [aliases.get((item["id"], key), key) for key in item["fields"]]
                    for item in services}
        self.assertEqual(set(labels), {name for keys in captions.values() for name in keys})
        for lang, filename in [("ko", "preview.html"), ("en", "preview-en.html")]:
            page = (ROOT / "website" / filename).read_text(encoding="utf-8")
            cards = re.findall(r'<li data-paid="[01]">.*?<code>([a-z0-9-]+)</code>(.*?)</li>', page, re.S)
            self.assertCountEqual(ids, [provider for provider, _ in cards])
            for provider, detail in cards:
                fields = captions[provider]
                actual = re.findall(r"<small [^>]*>([^<]*)</small>", detail)
                heading = "설정 항목" if lang == "ko" else "Settings"
                expected = heading + "  " + " / ".join(labels[name][lang] for name in fields)
                self.assertEqual([unescape(value) for value in actual],
                                 [expected] if fields else [], (lang, provider))
        for label in labels.values():
            self.assertTrue(label["ko"].strip() and label["en"].strip())
        for item in preview["providers"]:
            actual = rust[item["id"]]
            self.assertEqual(item["name"], display.get(item["id"], actual["name"]))
            for language, key in [("en", "guide"), ("ko", "guide_ko")]:
                self.assertTrue(actual[key].strip())
                self.assertEqual(item[language], actual[key])
            for key in ["fields", "paid", "units"]:
                self.assertEqual(item[key], actual[key])
            if item["icon"]:
                self.assertTrue((ROOT / "website/assets/providers" / item["icon"]).is_file())

    def test_preview_archives_match_both_guides(self):
        manifest = (ROOT / "rust/Cargo.toml").read_text(encoding="utf-8")
        version = re.search(r'^version = "([^"]+)"', manifest, re.M)[1]
        data = (ROOT / "website/preview-providers.json").read_text(encoding="utf-8")
        self.assertIn(f'"version": "{version}"', data)
        for path in ["docs/rust-preview.md", "docs/ko/rust-preview.md"]:
            guide = (ROOT / path).read_text(encoding="utf-8")
            self.assertIn(f"CodeRim-Preview-{version}-macOS-universal.zip", guide)
            for arch in ("arm64", "x64"):
                self.assertIn(f"CodeRim-Rust-Windows-{version}-{arch}-preview.zip", guide)


if __name__ == "__main__":
    unittest.main()
