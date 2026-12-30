#!/usr/bin/env python3
"""Verify CI path selection with real commits in disposable Git repositories."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[2] / 'Scripts/ci_apple_changes.sh'


class AppleChangesTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='coderim-apple-changes-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull)
        self.git('init', '--quiet')
        self.git('config', 'user.name', 'CI fixture')
        self.git('config', 'user.email', 'ci@example.invalid')
        self.write('Sources/original.swift')
        self.commit()
        self.base = self.git('rev-parse', 'HEAD').strip()

    def git(self, *args):
        return subprocess.check_output(['git', *args], cwd=self.root, env=self.env, text=True)

    def write(self, name):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('fixture\n')

    def commit(self):
        self.git('add', '.')
        self.git('commit', '--quiet', '-m', 'fixture')

    def expect(self, value, base=None):
        result = subprocess.run(['bash', str(SCRIPT), *(base if base is not None else [self.base])],
                                cwd=self.root, env=self.env, capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        values = value if isinstance(value, tuple) else (value, value, value)
        self.assertEqual(result.stdout, ''.join(f'{key}={str(selected).lower()}\n'
            for key, selected in zip(['macos', 'ios', 'release'], values)))

    def test_unchanged_checkout_skips_apple_jobs(self):
        self.expect(False)

    def test_fast_checks_use_both_mac_shards_and_link_both_test_bundles(self):
        workflow = (SCRIPT.parents[1] / '.github/workflows/ci.yml').read_text(encoding='utf-8')
        job = workflow.split('\n  apple-tests:\n', 1)[1].split('\n  build-and-test:\n', 1)[0]
        self.assertIn("""needs.apple-changes.outputs.full == 'true' && '["full"]' || '["app","data"]'""", job)
        self.assertIn("format('--pr {0}', matrix.phase)", job)
        self.assertIn("github.event_name == 'workflow_dispatch' || github.ref_type == 'tag'", workflow)
        self.assertNotIn('debug/coderim-desktop --self-test', job)
        self.assertIn('fail-fast: false', job)
        self.assertNotIn('continue-on-error', job)
        self.assertIn("tags: ['v*']", workflow)
        self.assertIn("github.ref_type == 'tag' && 'release' || github.event_name", workflow)
        self.assertIn('--simulator-only --build-only', workflow)
        self.assertIn('FULL: ${{ needs.apple-changes.outputs.full }}', workflow)
        self.assertIn('python3 -B apple/ios.py\n', workflow)

    def test_manual_platform_choice_never_narrows_tag_or_automatic_checks(self):
        def scopes(event, suite):
            output = subprocess.check_output(['bash', str(SCRIPT), self.base, event, suite],
                                             cwd=self.root, env=self.env, text=True)
            return {k for k, v in (line.split('=') for line in output.splitlines()) if v == 'true'}
        both = {'macos', 'ios', 'swift_ios', 'release'}
        self.assertEqual(scopes('workflow_dispatch', 'full'), both)
        self.assertEqual(scopes('workflow_dispatch', ''), both)
        self.assertEqual(scopes('workflow_dispatch', 'macos'), {'macos', 'release'})
        self.assertEqual(scopes('workflow_dispatch', 'iphone'), {'ios', 'swift_ios'})
        self.assertEqual(scopes('release', 'iphone'), both)
        self.write('rust/crates/presentation/src/lib.rs')
        self.commit()
        for event in ('pull_request', 'push'):
            self.assertEqual(scopes(event, 'macos'), {'macos', 'ios'})
        result = subprocess.run(['bash', str(SCRIPT), self.base, 'workflow_dispatch', 'unknown'],
                                cwd=self.root, env=self.env, capture_output=True)
        self.assertNotEqual(result.returncode, 0)

    def test_release_checks_universal_rust_app_and_signed_channel_inputs(self):
        workflow = (SCRIPT.parents[1] / '.github/workflows/ci.yml').read_text(encoding='utf-8')
        job = workflow.split('\n  release-build:\n', 1)[1]
        self.assertIn('runs-on: macos-26', job)
        self.assertIn('rustup target add aarch64-apple-darwin x86_64-apple-darwin', job)
        self.assertIn('python3 -B -u apple/macos.py', job)
        self.assertIn('python3 -B apple/mac_appcast.py --check-only "$work"', job)
        self.assertIn('verify_license_notices.sh', job)
        self.assertNotIn('continue-on-error', job)
        self.assertNotIn('swift-tests', workflow)
        self.assertNotIn('matrix.client', job)
        self.assertIn('needs: [apple-changes, checks, apple-tests, ios-tests, release-build]', workflow)

    def test_fast_and_distribution_scopes(self):
        def scopes(event):
            output = subprocess.check_output(['bash', str(SCRIPT), self.base, event],
                                             cwd=self.root, env=self.env, text=True)
            return dict(line.split('=') for line in output.splitlines())

        self.write('rust/apps/desktop/src/main.rs')
        self.commit()
        for event in ('pull_request', 'push'):
            self.assertEqual(scopes(event), dict(macos='true', ios='false', release='false',
                                                 swift_ios='false'))
        for event in ('workflow_dispatch', 'release'):
            self.assertEqual(set(scopes(event).values()), {'true'})
        self.write('rust/apple/Mac/HostServices.swift')
        self.commit()
        self.assertEqual(scopes('pull_request')['macos'], 'true')
        self.assertEqual(scopes('pull_request')['swift_ios'], 'false')
        self.write('iOS/CodeRimMobile/App.swift')
        self.commit()
        for event in ('pull_request', 'push'):
            self.assertEqual(scopes(event), dict(macos='true', ios='true', swift_ios='true', release='false'))

    def test_rust_phone_sources_do_not_require_a_mac_or_the_legacy_project(self):
        self.write('rust/apple/Phone/PhoneSession.swift')
        self.commit()
        for event in ('pull_request', 'push'):
            output = subprocess.check_output(['bash', str(SCRIPT), self.base, event],
                                             cwd=self.root, env=self.env, text=True)
            self.assertEqual(dict(line.split('=') for line in output.splitlines()),
                             dict(macos='false', ios='true', swift_ios='false', release='false'))

    def test_documentation_and_nonapple_trees_skip_apple_jobs(self):
        for path in ['docs/guide.md', 'Documentation/reference.md', 'website/app.js',
                     'MobileRelay/src/http.mjs', 'README.md', 'Sources/README.md']:
            self.write(path)
        self.commit()
        self.expect(False)

    def test_windows_and_its_workflows_skip_apple_jobs(self):
        for path in ['rust/platform/windows/src/lib.rs', 'rust/compat/baseline/windows/Reference.cs',
                     'rust/apps/update-worker/src/main.rs', 'Windows/src/App.cs', '.github/workflows/windows.yml',
                     '.github/workflows/windows-desktop-probe.yml']:
            self.write(path)
        self.commit()
        self.expect(False)

    def test_mixed_apple_and_docs_changes_run_apple_jobs(self):
        self.write('docs/guide.md')
        self.write('Sources/new.swift')
        self.commit()
        self.expect(True)

    def test_apple_file_moved_to_windows_still_runs_apple_jobs(self):
        (self.root / 'Windows').mkdir()
        self.git('mv', 'Sources/original.swift', 'Windows/original.swift')
        self.commit()
        self.assertTrue(self.git('diff', '--name-status', '--find-renames', self.base, 'HEAD').startswith('R100\t'))
        self.expect(True)

    def test_shared_and_unknown_paths_run_apple_jobs(self):
        for path in ['Tests/Fixtures/pairing.txt', 'rust/Cargo.toml', 'rust/crates/domain/src/lib.rs',
                     'rust/crates/mobile/README.md',
                     'rust/platform/apple-bridge/src/lib.rs', 'rust/apple/Shared/Bridge.swift',
                     'rust/apple/macos.py', '.gitattributes', 'rust/apple/mac_resources.py', 'rust/Cargo.lock',
                     'Sources/CodeRimShared/MobileModels.swift', 'Config/Release.env',
                     'Sources/Shared.swift', 'Scripts/test.sh', '.github/workflows/ci.yml', 'unknown/source.txt']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect(True)

    def test_ios_changes_select_only_ios(self):
        for path in ['rust/apple/Phone/App.swift', 'rust/apple/PhoneShared/ko.lproj/Localizable.strings',
                     'rust/apple/Live/Live.swift', 'rust/apple/Tests/Fixture.swift',
                     'rust/apple/Tests/PhoneUnitTests.swift', 'rust/apple/Tests/PhoneUITests.swift',
                     'rust/apple/ios.py', 'rust/apple/phone_signing.py',
                     'iOS/CodeRimMobile/MobileAppModel.swift', 'iOS/CodeRimLiveActivity/CodeRimLiveViews.swift',
                     'iOS/CodeRimMobileTests/MobileContractTests.swift', 'iOS/generate_project.py',
                     'iOS/Config/CodeRimMobile-Info.plist', 'iOS/CodeRimMobile.xcodeproj/project.pbxproj']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect((False, True, False))

    def test_mac_runtime_changes_select_tests_and_release(self):
        for path in ['rust/platform/macos/src/lib.rs', 'rust/compat/baseline/macos/codex.sql',
                     'rust/apple/Mac/HostServices.swift', 'rust/apple/mac_channel.py',
                     'rust/apple/Widgets/WidgetModel.swift', 'rust/apple/Tests/WidgetSmoke.swift',
                     'rust/apple/Tests/HostSmoke.swift', 'rust/apps/desktop/src/main.rs',
                     'rust/apps/cli/src/main.rs', 'Config/RustPreview.env',
                     'Sources/CodeRim/Resources/ProviderLogos/OpenAI.svg',
                     'Sources/CodeRim/Resources/ProviderScripts/example.js',
                     'Assets/AppIcon.icns']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect((True, False, True))

    def test_mac_test_changes_skip_ios_and_release(self):
        for path in ['rust/compat/baseline/windows/usage.sql', 'rust/compat/baseline/windows/snapshot.json',
                     'rust/compat/baseline/windows/check.py', 'rust/crates/providers/README.md',
                     'website/providers.js', 'Windows/tests/cli_regression_tests.py',
                     'Windows/src/CodeRim.Core/Resources/pricing.json',
                     'Windows/src/CodeRim.Core/Resources/providers.json',
                     'Windows/src/CodeRim.Core/Services/InstallerUpdates.cs',
                     'Windows/src/CodeRim.Core/Services/UsageRepository.cs',
                     'Windows/src/CodeRim.Windows/Assets/ProviderLogos/Test.svg',
                     'rust/compat/baseline/windows/check.py']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect((True, False, False))

    def test_mixed_platform_changes_select_both_and_release(self):
        self.write('rust/platform/macos/src/native/notch.rs')
        self.write('iOS/CodeRimMobile/MobileAppModel.swift')
        self.commit()
        self.expect(True)

    def test_deleted_or_moved_files_keep_the_original_platform_checks(self):
        for path, expected in [('iOS/CodeRimMobile/App.swift', (False, True, False)),
                               ('rust/apple/Mac/HostServices.swift', (True, False, True)),
                               ('Sources/CodeRimShared/MobileModels.swift', (True, True, True))]:
            for moved in [False, True]:
                with self.subTest(path=path, moved=moved):
                    self.git('reset', '--hard', '--quiet', self.base)
                    self.write(path)
                    self.commit()
                    original = self.git('rev-parse', 'HEAD').strip()
                    if moved:
                        self.write('Windows/placeholder.txt')
                        self.git('mv', path, 'Windows/moved.swift')
                    else:
                        self.git('rm', path)
                    self.commit()
                    self.expect(expected, [original])

    def test_missing_or_zero_base_runs_all_jobs(self):
        for base in [[], [''], ['0'], ['0' * 40]]:
            with self.subTest(base=base):
                self.expect(True, base)

    def test_invalid_or_unavailable_base_runs_all_jobs(self):
        for base in ['not-a-revision', 'f' * 40]:
            with self.subTest(base=base):
                self.expect(True, [base])


if __name__ == '__main__':
    unittest.main()
