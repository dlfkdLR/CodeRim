"""Isolated package verifier tests. No executable, installer or real application is launched."""
import base64
from contextlib import redirect_stderr, redirect_stdout
import csv
import io
import json
from pathlib import Path
import plistlib
import shutil
import stat
import struct
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import packages as p

VERSION = "2.1.41-rust.1"
HEAD = "a" * 40
HASH = "b" * 64


class Checks(unittest.TestCase):
    def test_apple_preview_build_changes_for_every_revision(self):
        for revision in ("1", "2", "113"):
            self.assertEqual(p.apple_version("2.1.41-rust." + revision), ("2.1.41", "20141." + revision))
        for invalid in ("2.1.41", "2.1.41-rust.", "2.1.41-rust.v2", "2.1.41-preview.2"):
            with self.assertRaises(p.Invalid):
                p.apple_version(invalid)

    def setUp(self):
        area = tempfile.TemporaryDirectory(prefix="coderim-qa-")
        self.addCleanup(area.cleanup)
        self.root = Path(area.name).resolve()
        self.src = self.root / "source.json"
        self.out = self.root / "published"

    def snapshot(self):
        for name in p.SOURCE_TREES + p.RESOURCE_TREES:
            (self.root / name).mkdir(parents=True, exist_ok=True)
        for key in p.STATIC_INPUTS | {p.CATALOG, "rust/apps/desktop/src/main.rs", "rust/crates/x/src/bin/demo.rs"}:
            if key != "rust/Cargo.toml":
                p.write(self.root / key, b"fixture")
        p.write(self.root / "rust/Cargo.toml", f'version = "{VERSION}"\n'.encode())
        with mock.patch.object(p, "command", return_value=(HEAD.encode(), b"")):
            return p.source_snapshot(self.root)

    def test_shared_and_local_fixtures_change_source_identity(self):
        initial = self.snapshot()
        for item in ["Tests/Fixtures/usage-periods-v1.json", "Tests/Fixtures/mobile-pairing-v1.txt",
                     "MobileRelay/test/baseline.test.mjs", "MobileRelay/src/store.mjs",
                     "rust/compat/baseline/macos/inputs/codex/synthetic.jsonl"]:
            with self.subTest(item=item), mock.patch.object(p, "command", return_value=(HEAD.encode(), b"")):
                p.write(self.root / item, b"synthetic input")
                after = p.source_snapshot(self.root)
                self.assertIn(item, after["inputs"])
                self.assertNotEqual(initial["sourceDigest"], after["sourceDigest"])
                initial = after

    def test_snapshot_includes_uncommitted_sources_skips_churn_and_has_no_absolute_paths(self):
        source = self.snapshot()
        self.assertEqual(source["gitHead"], HEAD)
        self.assertEqual(source["version"], VERSION)
        self.assertIn("rust/crates/x/src/bin/demo.rs", source["inputs"])
        self.assertIn(p.PRICING, source["inputs"])
        self.assertIn("rust/crates/providers/README.md", source["inputs"])
        self.assertNotIn(str(self.root), str(source))
        for output in ["rust/compat/collector-macos-arm64.json", "rust/compat/baseline/macos/panel-idle.json",
                       "rust/platform/windows/README.md", "rust/crates/x/target/debug/deps/example.rs"]:
            p.write(self.root / output, b"timestamps and measurements")
        with mock.patch.object(p, "command", return_value=(HEAD.encode(), b"")):
            self.assertEqual(p.source_snapshot(self.root), source)
            p.emit(self.src, source)
            p.match_source(self.src, source)
            (self.root / p.PRICING).write_bytes(b"new")
            with self.assertRaises(p.Invalid):
                p.match_source(self.src, p.source_snapshot(self.root))
        with self.assertRaises(p.Invalid):
            p.match_source(self.src, {**source, "gitHead": "c" * 40})

    def test_cli_requires_all_candidates_and_source_and_never_leaks_paths(self):
        secret = "synthetic-private-value"
        for args in [[], ["--snapshot", secret, "--mac", secret],
                     ["--mac", secret, "--ios", secret, "--windows", secret, "--relay", secret, "--output", secret]]:
            out = io.StringIO()
            with self.assertRaises(SystemExit), redirect_stderr(out):
                p.main(args)
            self.assertNotIn(secret, out.getvalue())
        self.src.write_bytes(secret.encode())
        with redirect_stderr(io.StringIO()) as err:
            self.assertEqual(p.main(["--snapshot", str(self.src)]), 1)
        self.assertNotIn(str(self.root), err.getvalue())
        self.assertEqual(self.src.read_text(), secret)

    def test_assembly_rechecks_inputs_and_never_replaces_a_destination(self):
        source = self.snapshot()
        args = ["--source", str(self.src), "--output", str(self.out)]
        for key in ("mac", "windows", "ios", "relay", "site"):
            folder = self.root / "candidates" / key
            folder.mkdir(parents=True)
            args.extend(["--" + key, str(folder)])

        def fixture(work, stage, *_):
            p.write(stage / work.name / "synthetic.txt", b"fixture")
            return {"fixture": True}

        with redirect_stderr(io.StringIO()), redirect_stdout(io.StringIO()), \
                mock.patch.multiple(p, mac_package=fixture, windows_package=fixture,
                                    ios_package=fixture, relay_package=fixture, site_package=fixture), \
                mock.patch.object(p, "source_snapshot", return_value=source) as current:
            self.assertEqual(p.main(["--snapshot", str(self.src)]), 0)
            current.side_effect = [source, {**source, "version": "changed"}]
            self.assertEqual(p.main(args), 1)
            self.assertFalse(self.out.exists())
            current.side_effect = None
            self.assertEqual(p.main(args), 0)
            record = p.load(self.out / "manifest.json")
            self.assertNotIn(str(self.root), str(record))
            self.assertEqual(set(record["products"]), {"macOS", "Windows", "iOS", "relay", "website"})
            p.check_sums(self.out, set(record["files"]) | {"manifest.json"})
            before = p.tree(self.out)
            self.assertEqual(p.main(args), 1)
            self.assertEqual(p.tree(self.out), before)
            self.assertFalse(list(self.root.glob(".coderim-assembly-*")))

    def test_checksum_list_rejects_missing_extra_duplicate_and_changed_content(self):
        member = self.root / "one"
        member.write_bytes(b"one")
        checks = self.root / "SHA256SUMS"
        line = f"{p.digest(member)}  one\n"
        checks.write_text(line)
        p.check_sums(self.root, {"one"})
        for value in ["", line * 2, line.replace("one", "../one"), line + line.replace("one", "two"), HASH + "  one\n"]:
            checks.write_text(value)
            with self.assertRaises(p.Invalid):
                p.check_sums(self.root, {"one"})
        sidecar = self.root / "one.sha256"
        sidecar.write_text(line)
        self.assertEqual(p.sidecar(member), p.digest(member))
        member.write_bytes(b"two")
        with self.assertRaises(p.Invalid):
            p.sidecar(member)

    def test_repacked_archive_is_repeatable_and_keeps_executables(self):
        root = self.root / "fixture"
        p.write(root / "bin/tool", b"synthetic")
        (root / "bin/tool").chmod(0o755)
        items = p.tree(root)
        for file in ["a.zip", "b.zip"]:
            p.make_zip(root, items, self.root / file, "App")
        self.assertEqual(p.digest(self.root / "a.zip"), p.digest(self.root / "b.zip"))
        with zipfile.ZipFile(self.root / "a.zip") as z:
            self.assertTrue((z.getinfo("App/bin/tool").external_attr >> 16) & 0o111)
        (root / "link").symlink_to("bin/tool")
        with self.assertRaises(p.Invalid):
            p.tree(root)

    def test_zip_rejects_replaced_payload_links_and_unexpected_members(self):
        file = self.root / "synthetic.zip"
        expected = {"one": {"size": 3, "sha256": p.sha(b"123"), "executable": False}}
        for name, data, link in [("one", b"bad", False), ("../one", b"123", False),
                                 ("one", b"123", True), ("extra", b"123", False)]:
            with zipfile.ZipFile(file, "w") as z:
                info = zipfile.ZipInfo(name)
                if link:
                    info.external_attr = (stat.S_IFLNK | 0o777) << 16
                z.writestr(info, data)
            with self.assertRaises(p.Invalid):
                p.verify_zip(file, expected)

    def test_mac_record_rejects_stale_inputs_identity_signing_and_architecture(self):
        names = {"rust/Cargo.toml", "rust/Cargo.lock", "rust/rust-toolchain.toml",
                 "Config/RustPreview.env", "rust/apple/mac_channel.py", "rust/apple/mac_appcast.py",
                 "rust/apple/macos.py", "rust/apple/mac_distribution.py",
                 "rust/platform/macos/src/lib.rs", "rust/platform/apple-bridge/src/lib.rs",
                 "rust/crates/runtime/src/lib.rs", "rust/apps/desktop/src/main.rs", p.CATALOG,
                 "rust/apps/claude-bridge/src/main.rs", "rust/apps/cli/src/main.rs"}
        values = {name: HASH for name in names}
        source = {"version": VERSION, "gitHead": HEAD, "inputs": values}
        record = {"inputs": values, "version": VERSION, "baseCommit": HEAD, "architectures": p.MAC_ARCHES,
                  "inputDigest": p.sha(json.dumps(values, sort_keys=True).encode()),
                  "codeSigning": "ad hoc", "identifier": p.MAC_ID, "build": "20141.1",
                  "notarized": False, "sparkleFeedConfigured": True, "rustc": "rustc 1.99.1 (ab12 2026-05-04)",
                  "xcode": ["Xcode 27.3", "Build version 27C47"], "private": "do-not-copy"}
        p.emit(self.src, record)
        actual = p.mac_record(self.src, source, self.out / "evidence.json")
        self.assertNotIn("private", actual)
        self.assertNotIn("private", p.load(self.out / "evidence.json"))
        with self.assertRaises(p.Invalid):
            p.mac_record(self.src, {**source, "inputs": {**values, p.CATALOG: "f" * 64}})
        for field, value in [("inputDigest", HASH), ("version", "old"), ("architectures", p.MAC_ARCHES[:1]),
                             ("notarized", True), ("sparkleFeedConfigured", False), ("baseCommit", "other")]:
            self.src.write_text(json.dumps({**record, field: value}))
            with self.assertRaises(p.Invalid):
                p.mac_record(self.src, source)

    def test_only_local_cask_url_changes(self):
        original = self.root / "old" / "one.dmg"
        target = self.root / "new location" / "one.dmg"
        text = f'''cask "coderim-preview" do
  version "{VERSION}"
  sha256 "{HASH}"

  url "{original.as_uri()}"
  name "CodeRim Preview"
  desc "Local usage and limits in the menu bar"
  homepage "https://github.com/dlfkdLR/CodeRim"

  auto_updates true
  depends_on macos: :sonoma

  app "CodeRim Preview.app"
  binary "#{{appdir}}/CodeRim Preview.app/Contents/Helpers/coderim-preview"
end
'''
        updated = p.local_cask(text.encode(), original, target, VERSION, HASH).decode()
        self.assertEqual(updated, text.replace(original.as_uri(), target.as_uri()))
        self.assertIn("new%20location", updated)
        with self.assertRaises(p.Invalid):
            p.local_cask((text + "extra\n").encode(), original, target, VERSION, HASH)

    def test_mac_checks_both_slices_of_every_executable(self):
        app = self.root / "synthetic"
        for key in ("MacOS/coderim-desktop", "Helpers/coderim-preview", "Helpers/coderim-claude-bridge",
                    "PlugIns/CodeRimWidget.appex/Contents/MacOS/CodeRimWidget",
                    "Frameworks/libCodeRimHostServices.dylib"):
            target = app / "Contents" / key
            p.write(target, b"fixture")
            target.chmod(0o755)
        observed = []

        def simulate(*args):
            if "-archs" in args:
                return b"x86_64 arm64", b""
            if "--arch" in args:
                observed.append(args[-2])
                return b"", b"Signature=adhoc"
            return b"", b""

        with mock.patch.object(p, "command", side_effect=simulate):
            p.mac_signing(app)
        self.assertEqual(observed, ["arm64", "x86_64"] * 5)
        with mock.patch.object(p, "command", return_value=(b"arm64", b"Signature=adhoc")):
            with self.assertRaises(p.Invalid):
                p.mac_signing(app)
        with mock.patch.object(p, "command", return_value=(b"arm64 x86_64", b"Signature=other")):
            with self.assertRaises(p.Invalid):
                p.mac_signing(app)

    def test_mismatched_dmg_detaches_its_own_read_only_volume(self):
        calls = []

        def simulate(*args):
            calls.append(args[1])
            if args[1] != "attach":
                return b"", b""
            self.assertIn("-readonly", args)
            mount = args[args.index("-mountpoint") + 1]
            (mount / "Applications").symlink_to("/Applications")
            p.write(mount / "CodeRim Preview.app/fixture", b"mismatch")
            return plistlib.dumps({"system-entities": [{"mount-point": str(mount)}]}), b""

        with mock.patch.object(p, "command", side_effect=simulate):
            with self.assertRaises(p.Invalid):
                p.verify_dmg(self.root / "synthetic", {})
        self.assertEqual(calls, ["verify", "attach", "detach"])

    def test_apple_bundle_version_and_device_platform(self):
        info = {"CFBundleIdentifier": p.PHONE_ID, "CFBundleExecutable": "CodeRimPhone",
                "CFBundleVersion": "20141.1", "CFBundleShortVersionString": "2.1.41",
                "CFBundlePackageType": "APPL", "DTPlatformName": "iphoneos", "NSSupportsLiveActivities": True}
        file = self.root / "Info.plist"
        file.write_bytes(plistlib.dumps(info))
        p.apple_info(self.root, VERSION, p.PHONE_ID, "CodeRimPhone", ios=True)
        for field, value in [("CFBundleIdentifier", "other"), ("CFBundleVersion", "1"),
                             ("DTPlatformName", "iphonesimulator")]:
            file.write_bytes(plistlib.dumps({**info, field: value}))
            with self.assertRaises(p.Invalid):
                p.apple_info(self.root, VERSION, p.PHONE_ID, "CodeRimPhone", ios=True)

    def test_ios_requires_every_current_unit_and_ui_test(self):
        summary = {"totalTestCount": 1, "passedTests": 1, "failedTests": 0, "skippedTests": 0,
                   "result": "Passed", "expectedFailures": 0}
        tests = {"testNodes": [{"children": [{"nodeType": "Test Case", "result": "Passed", "name": "testOne()"}]}]}
        self.assertEqual(p.validate_summary(summary, tests, ["testOne"])["passedTests"], 1)
        for field, value in [("totalTestCount", 2), ("passedTests", 0), ("failedTests", 1),
                             ("skippedTests", 1), ("result", "Failed"), ("expectedFailures", 1)]:
            with self.assertRaises(p.Invalid):
                p.validate_summary({**summary, field: value}, tests, ["testOne"])
        with self.assertRaises(p.Invalid):
            p.validate_summary(summary, tests, ["testOther"])
        with self.assertRaises(p.Invalid):
            p.ios_tests(self.root)

    def test_windows_inventory_matches_staged_bytes_exactly(self):
        target = self.root / "portable" / "asset"
        p.write(target, b"fixture")
        record = {"schema": 1, "product": "CodeRim", "architecture": "arm64", "version": "2.1.41",
                  "files": [{"path": "asset", "size": 7, "sha256": p.digest(target)}]}
        p.emit(self.root / "portable.inventory.json", record)
        p.inventory(self.root, "portable", "arm64", "2.1.41")
        for arch, version in [("x64", "2.1.41"), ("arm64", "2.1.40")]:
            with self.assertRaises(p.Invalid):
                p.inventory(self.root, "portable", arch, version)
        p.write(target.parent / "unexpected.dll", b"extra")
        with self.assertRaises(p.Invalid):
            p.inventory(self.root, "portable", "arm64", "2.1.41")
        (target.parent / "unexpected.dll").unlink()
        target.write_bytes(b"changed")
        with self.assertRaises(p.Invalid):
            p.inventory(self.root, "portable", "arm64", "2.1.41")

    def test_windows_machine_subsystem_runtime_and_version(self):
        for arch, (_, machine) in p.WIN_ARCHES.items():
            data = bytearray(512)
            data[:2] = b"MZ"
            struct.pack_into("<I", data, 60, 64)
            data[64:68] = b"PE\0\0"
            for offset, value in [(4, machine), (24, 0x20B), (92, 2), (156, 1)]:
                struct.pack_into("<H", data, 64 + offset, value)
            struct.pack_into("<IIIIII", data, 340, 0xFEEF04BD, 0x10000, 131073, 41 << 16, 131073, 41 << 16)
            data.extend(b"PerMonitorV2")
            p.check_pe(data, arch, "CodeRim.exe", "2.1.41")
            with self.assertRaises(p.Invalid):
                p.check_pe(data, arch, "CodeRim.exe", "2.1.42")
            for offset in (4, 24, 92, 156, 168, 248):
                changed = data.copy()
                changed[64 + offset] ^= 1
                with self.assertRaises(p.Invalid):
                    p.check_pe(changed, arch, "CodeRim.exe", "2.1.41")

    def test_msix_requires_correct_local_identity_and_aliases(self):
        data = '''<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
          xmlns:d="http://schemas.microsoft.com/appx/manifest/desktop/windows10/6"
          xmlns:r="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities">
        <Identity Name="CodeRim.Rust.Preview.LocalTest" Publisher="CN=CodeRim Local Test"
                  Version="2.1.41.0" ProcessorArchitecture="x64"/>
        <Properties><d:RegistryWriteVirtualization>disabled</d:RegistryWriteVirtualization></Properties>
        <Capabilities><r:Capability Name="runFullTrust"/><r:Capability Name="unvirtualizedResources"/></Capabilities>
        <Applications><Application Id="CodeRim" Executable="CodeRim.exe" EntryPoint="Windows.FullTrustApplication"/>
        <Application Executable="CodeRimCLI.exe">
          <ExecutionAlias Alias="coderim-preview.exe"/><ExecutionAlias Alias="CodeRimRustPreviewCLI.exe"/>
        </Application></Applications></Package>'''
        self.src.write_text(data)
        p.msix_manifest(self.src, "x64", "2.1.41")
        for value in ("CodeRim Local Test", "CodeRim.Rust.Preview.LocalTest", "coderim-preview.exe", "x64",
                      'Id="CodeRim"', "Windows.FullTrustApplication", "disabled", "runFullTrust",
                      "unvirtualizedResources"):
            self.src.write_text(data.replace(value, 'Id="Other"' if value == 'Id="CodeRim"' else "unexpected"))
            with self.assertRaises(p.Invalid):
                p.msix_manifest(self.src, "x64", "2.1.41")

    def test_msix_verifies_each_block_and_coverage(self):
        data = b"1" * 65536 + b"2"
        hashes = [base64.b64encode(bytes.fromhex(p.sha(b))).decode() for b in (data[:-1], data[-1:])]
        content = b'''<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
          <Default ContentType="application/vnd.ms-appx.manifest+xml" Extension="xml"/>
          <Override ContentType="application/vnd.ms-appx.blockmap+xml" PartName="/AppxBlockMap.xml"/></Types>'''
        for mode in ("valid", "missing", "wrong"):
            archive = self.root / (mode + ".zip")
            blocks = {"valid": hashes, "missing": hashes[:1], "wrong": hashes[::-1]}[mode]
            with zipfile.ZipFile(archive, "x") as z:
                z.writestr("payload", data)
                z.writestr("[Content_Types].xml", content)
                z.writestr("AppxBlockMap.xml", '<BlockMap xmlns="http://schemas.microsoft.com/appx/2010/blockmap" '
                           'HashMethod="http://www.w3.org/2001/04/xmlenc#sha256"><File Name="payload" Size="65537">'
                           + "".join(f'<Block Hash="{h}"/>' for h in blocks) + "</File></BlockMap>")
            items = {"payload": {"size": len(data), "sha256": p.sha(data)}}
            if mode == "valid":
                self.assertEqual(p.verify_zip(archive, items, msix=True), 2)
            else:
                with self.assertRaises(p.Invalid):
                    p.verify_zip(archive, items, msix=True)

    def test_relay_exactly_twelve_current_inputs_and_checksum_file(self):
        folder = self.root / "worker"
        (folder / "src").mkdir(parents=True)
        repo = p.ROOT / "rust/apps/relay"
        for script in (repo / "worker").glob("*.mjs"):
            shutil.copyfile(script, folder / "src" / script.name)
        shutil.copyfile(repo / "wrangler.toml", folder / "wrangler.toml")
        wasm = folder / "src/relay.wasm"
        wasm.write_bytes(b"\0asm\x01\0\0\0\x00\x02\x01x")
        notices = "CodeRim Rust Preview · Relay\n"
        for row in csv.DictReader(p.read(p.ROOT / "rust/dependencies.csv").decode().splitlines()):
            if row["crate"] in {"serde", "serde_json", "sha2"}:
                notices += f"\n{row['crate']} {row['version']} · {row['SPDX']}\n{row['repository']}\nfixture\n"
        (folder / "THIRD-PARTY-NOTICES.txt").write_text(notices)
        sums = p.hashes(p.tree(folder))
        p.write(folder / "SHA256SUMS", "".join(f"{value}  {key}\n" for key, value in sums.items()).encode())
        candidate = p.source_snapshot(p.ROOT)
        details = p.relay_package(folder, self.out, candidate)
        self.assertEqual(details["checksumsVerified"], 12)
        with zipfile.ZipFile(next((self.out / "relay").glob("*.zip"))) as z:
            self.assertEqual(set(z.namelist()), set(sums) | {"SHA256SUMS"})
        stale = {**candidate, "inputs": {**candidate["inputs"], "rust/apps/relay/wrangler.toml": HASH}}
        with self.assertRaises(p.Invalid):
            p.relay_package(folder, self.out, stale)
        wasm.write_bytes(b"changed")
        with self.assertRaises(p.Invalid):
            p.relay_package(folder, self.out, candidate)
        (folder / "extra").touch()
        with self.assertRaises(p.Invalid):
            p.relay_package(folder, self.out, candidate)


if __name__ == "__main__":
    unittest.main()
