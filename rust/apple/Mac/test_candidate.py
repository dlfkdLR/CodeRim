"""Synthetic Mac packaging tests. No installs, network, launch or signing."""
import plistlib
from pathlib import Path
import shutil
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import macos
from mac_channel import channel
from mac_appcast import release_url
from mac_distribution import cask_definition

VERSION = "2.1.41-rust.1"


class Candidate(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="CodeRim test's ")
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.app = self.base / "CodeRim Preview.app"
        self.contents = self.app / "Contents"
        self.cli = self.contents / "Helpers/coderim-preview"
        self.cli.parent.mkdir(parents=True)
        self.cli.write_bytes(b"synthetic helper")
        self.cli.chmod(0o755)
        self.bin = self.base / "bin"
        self.bin.mkdir()
        self.info = macos.app_info(VERSION, "2.1.41", "20141.1")
        (self.contents / "Info.plist").write_bytes(plistlib.dumps(self.info))

    def test_successive_previews_have_distinct_build_numbers(self):
        for revision in [1, 2, 12]:
            version = "2.1.41-rust." + str(revision)
            data = {"packages": [{"name": "coderim-desktop", "version": version}]}
            self.assertEqual(macos.version_info(data), (version, "2.1.41", f"20141.{revision}"))

    def test_portability_inspects_both_slices(self):
        def read(*args):
            if "vtool" in args:
                return "minos 14.0\nminos 14.0"
            result = "arm64:\n\t/usr/lib/libSystem.B.dylib"
            if "all" in args or "x86_64" in args:
                result += "\nx86_64:\n\t/private/fixture-only.dylib"
            return result
        with patch.object(macos, "read", read), self.assertRaises(RuntimeError):
            macos.check_runtime(self.cli)

    def test_installed_copy_includes_matching_bytes_and_executable_bits(self):
        before = macos.bundle_tree(self.app)
        moved = self.base / "moved" / self.app.name
        shutil.copytree(self.app, moved)
        self.assertEqual(macos.bundle_tree(moved), before)
        helper = moved / self.cli.relative_to(self.app)
        helper.chmod(0o644)
        self.assertNotEqual(macos.bundle_tree(moved), before)
        helper.chmod(0o755)
        helper.write_bytes(b"different helper")
        self.assertNotEqual(macos.bundle_tree(moved), before)
        with self.assertRaisesRegex(RuntimeError, "Installed files differ"):
            macos.verify(moved, VERSION, expected=before)

    def test_widget_checks_signature_and_snapshot_access_for_each_slice(self):
        identifier = macos.IDENTITY + ".widget"

        def run(*args, **kwargs):
            arch = args[args.index("--arch") + 1]
            info = macos.widget_entitlements()
            signature = "adhoc"
            name = identifier
            if arch == "x86_64":
                if invalid == "entitlements":
                    info["com.apple.security.temporary-exception.files.home-relative-path.read-only"] = [
                        "/Library/Application Support/CodexMeter/Companion/snapshot.json"
                    ]
                if invalid == "signature":
                    signature = "other"
                if invalid == "identifier":
                    name = "dev.codexmeter.CodexMeter.widget"
            return SimpleNamespace(stdout=plistlib.dumps(info),
                                   stderr=f"Signature={signature}\nIdentifier={name}\n")

        with patch.object(macos, "run", run):
            invalid = None
            macos.verify_local_signature(self.cli, identifier)
            for invalid in ["entitlements", "signature", "identifier"]:
                with self.subTest(invalid=invalid), self.assertRaises(RuntimeError):
                    macos.verify_local_signature(self.cli, identifier)

    def test_sparkle_symlinks_stay_with_their_framework(self):
        framework = self.contents / "Frameworks/Sparkle.framework"
        binary = framework / "Versions/B/Sparkle"
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b"framework")
        (framework / "Versions/Current").symlink_to("B")
        (framework / "Sparkle").symlink_to("Versions/Current/Sparkle")
        self.assertEqual(len(macos.bundle_tree(self.app)), 5)
        (framework / "Sparkle").unlink()
        (framework / "Sparkle").symlink_to("../../Helpers/coderim-preview")
        with self.assertRaises(RuntimeError):
            macos.bundle_tree(self.app)

    def test_archive_contains_only_the_preview(self):
        archive = self.base / "candidate.zip"
        with zipfile.ZipFile(archive, "x") as files:
            files.write(self.cli, self.cli.relative_to(self.base))
        macos.check_archive(archive, self.app.name)
        with zipfile.ZipFile(archive, "a") as files:
            files.writestr("CodeRim.app/Contents/Info.plist", b"stable")
        with self.assertRaises(RuntimeError):
            macos.check_archive(archive, self.app.name)

    def test_update_defaults_are_scoped_to_the_preview_and_support_offline_builds(self):
        defaults = channel()
        self.assertEqual(defaults["SUFeedURL"],
                         "https://raw.githubusercontent.com/dlfkdLR/CodeRim/update-feed/preview/appcast.xml")
        stable = (Path(__file__).resolve().parents[3] / "Config/Release.env").read_text()
        self.assertNotIn("SPARKLE_PUBLIC_KEY=" + defaults["SUPublicEDKey"], stable)
        self.assertEqual(defaults["SUScheduledCheckInterval"], 86_400)
        for mode, checks, install in (("manual", False, False), ("notify", True, False),
                                      ("automatic", True, True)):
            info = channel(mode)
            for flag in ("SURequireSignedFeed", "SUVerifyUpdateBeforeExtraction", "SUAllowsAutomaticUpdates"):
                self.assertIs(info[flag], True)
            self.assertIs(info["SUEnableAutomaticChecks"], checks)
            self.assertIs(info["SUAutomaticallyUpdate"], install)
            self.assertEqual(info["SUSignedFeedFailureExpirationInterval"], 0)
        self.assertNotIn("SUFeedURL", channel("off"))
        self.assertEqual(release_url(VERSION), "https://github.com/dlfkdLR/CodeRim/releases/download/"
                         f"v{VERSION}/CodeRim-Preview-{VERSION}-macOS-universal.zip")
        for invalid in ("2.1.41", "2.1.41-rust.0", "example/2.1.41-rust.1"):
            with self.assertRaises(ValueError):
                release_url(invalid)
        for mode, feed, key in [
            ("off", defaults["SUFeedURL"], defaults["SUPublicEDKey"]),
            ("notify", defaults["SUFeedURL"], None),
            ("manual", None, defaults["SUPublicEDKey"]),
            ("automatic", "https://example.org/appcast.xml", defaults["SUPublicEDKey"]),
        ]:
            with self.assertRaises(ValueError):
                channel(mode, feed, key)

    def test_mac_product_and_widget_identities_are_checked_together(self):
        widget = {
            "CFBundleIdentifier": macos.IDENTITY + ".widget",
            "CFBundleExecutable": macos.WIDGET,
            "CFBundlePackageType": "XPC!",
            "CFBundleVersion": "20141.1",
            "CFBundleShortVersionString": "2.1.41",
            "NSExtension": {"NSExtensionPointIdentifier": "com.apple.widgetkit-extension"},
        }
        macos.verify_info(self.info, widget, VERSION)
        for key, value in [("CFBundleIdentifier", "dev.codexmeter.CodexMeter"),
                           ("CFBundleVersion", "20141.2"), ("CFBundleExecutable", "legacy-cli"),
                           ("CFBundleURLTypes", [{"CFBundleURLSchemes": ["coderim"]}]),
                           ("SUEnableAutomaticChecks", False), ("SUAutomaticallyUpdate", False)]:
            with self.subTest(key=key), self.assertRaises(RuntimeError):
                macos.verify_info({**self.info, key: value}, widget, VERSION)
        for key in ("CFBundleExecutable", "CFBundleShortVersionString", "CFBundleVersion", "CFBundleIdentifier"):
            with self.subTest(widget=key), self.assertRaises(RuntimeError):
                macos.verify_info(self.info, {**widget, key: "other"}, VERSION)

    def test_configured_preview_feed_does_not_change_channel_or_automatic_settings(self):
        settings = macos.update_settings("https://fixture.invalid/preview/feed.xml",
                                         "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=", True)
        info = macos.app_info(VERSION, "2.1.41", "20141.1", settings)
        widget = {
            "CFBundleIdentifier": macos.IDENTITY + ".widget", "CFBundleExecutable": macos.WIDGET,
            "CFBundlePackageType": "XPC!", "CFBundleVersion": "20141.1",
            "CFBundleShortVersionString": "2.1.41",
            "NSExtension": {"NSExtensionPointIdentifier": "com.apple.widgetkit-extension"},
        }
        macos.verify_info(info, widget, VERSION, settings)
        for changed in [self.info, {**info, "SURequireSignedFeed": 1},
                        {**info, "SUFeedURL": "https://fixture.invalid/production/feed.xml"}]:
            with self.assertRaises(RuntimeError):
                macos.verify_info(changed, widget, VERSION, settings)

    def test_manual_cli_round_trip_preserves_stable_link_and_another_preview(self):
        legacy = self.bin / "coderim"
        legacy.symlink_to("../stable")
        link = macos.change(self.app, self.bin, True)
        self.assertEqual(macos.change(self.app, self.bin, True), link)
        self.assertEqual(link.resolve(), self.cli.resolve())
        other = self.base / "other" / self.app.name
        shutil.copytree(self.app, other)
        for install in (True, False):
            with self.assertRaises(FileExistsError):
                macos.change(other, self.bin, install)
        self.assertEqual(link.resolve(), self.cli.resolve())
        macos.change(self.app, self.bin, False)
        self.assertFalse(link.is_symlink())
        self.assertEqual(legacy.readlink(), Path("../stable"))
        link.write_bytes(b"unrelated")
        with self.assertRaises(FileExistsError):
            macos.change(self.app, self.bin, True)
        self.assertEqual(link.read_bytes(), b"unrelated")

    def test_local_cask_keeps_preview_name_version_path_and_helper(self):
        image = self.base / "candidate.dmg"
        image.write_bytes(b"synthetic package")
        spec = cask_definition(image, VERSION)
        self.assertIn(image.resolve().as_uri(), spec)
        self.assertIn("auto_updates true", spec)
        self.assertIn("auto_updates false", cask_definition(image, VERSION, auto_updates=False))
        self.assertIn('version "' + VERSION + '"', spec)
        self.assertIn('app "CodeRim Preview.app"', spec)
        self.assertIn('/CodeRim Preview.app/Contents/Helpers/coderim-preview"', spec)
        with self.assertRaises(ValueError):
            cask_definition(image, "2.1.41")


if __name__ == "__main__":
    unittest.main()
