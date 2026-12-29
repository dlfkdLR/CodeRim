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

    def test_mac_pr_requires_both_app_and_data_jobs(self):
        workflow = (SCRIPT.parents[1] / '.github/workflows/ci.yml').read_text(encoding='utf-8')
        job = workflow.split('\n  apple-tests:\n', 1)[1].split('\n  swift-tests:\n', 1)[0]
        self.assertIn("""github.event_name == 'pull_request' && '["app","data"]' || '["full"]'""", job)
        self.assertIn("format('--pr {0}', matrix.phase)", job)
        self.assertIn('fail-fast: false', job)
        self.assertNotIn('continue-on-error', job)

    def test_release_checks_build_both_clients_independently(self):
        workflow = (SCRIPT.parents[1] / '.github/workflows/ci.yml').read_text(encoding='utf-8')
        job = workflow.split('\n  release-build:\n', 1)[1]
        self.assertIn('client: [rust, swift]', job)
        self.assertIn("matrix.client == 'rust' && 'macos-26' || 'macos-26-intel'", job)
        self.assertIn('rustup target add aarch64-apple-darwin x86_64-apple-darwin', job)
        self.assertIn('fail-fast: false', job)
        self.assertNotIn('continue-on-error', job)
        steps = job.split('\n      - ')
        for client, command in [('rust', 'python3 -B apple/macos.py'), ('swift', 'Scripts/build_release.sh'),
                                ('swift', 'lipo -archs')]:
            with self.subTest(command=command):
                step, = [s for s in steps if command in s]
                self.assertIn(f"if: matrix.client == '{client}'", step)

    def test_pull_request_scopes_keep_legacy_checks_for_changed_inputs(self):
        def scopes(event):
            output = subprocess.check_output(['bash', str(SCRIPT), self.base, event],
                                             cwd=self.root, env=self.env, text=True)
            return dict(line.split('=') for line in output.splitlines())

        self.write('rust/apps/desktop/src/main.rs')
        self.commit()
        self.assertEqual(scopes('pull_request'), dict(macos='true', ios='true', release='false',
                                                      swift='false', swift_ios='false'))
        self.write('Sources/CodeRim/App.swift')
        self.commit()
        self.assertEqual(scopes('pull_request')['swift'], 'true')
        self.assertEqual(scopes('pull_request')['swift_ios'], 'false')
        self.write('iOS/CodeRimMobile/App.swift')
        self.commit()
        self.assertEqual(scopes('pull_request')['swift_ios'], 'true')
        for event in ('push', 'workflow_dispatch'):
            self.assertEqual(set(scopes(event).values()), {'true'})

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
                     'rust/platform/apple-bridge/src/lib.rs', 'rust/apps/desktop/src/main.rs', '.gitattributes', 'Package.swift', 'Package.resolved',
                     'Sources/CodeRimShared/MobileModels.swift', 'Config/Info.plist',
                     'Sources/Shared.swift', 'Scripts/test.sh', '.github/workflows/ci.yml', 'unknown/source.txt']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect(True)

    def test_ios_changes_select_only_ios(self):
        for path in ['iOS/CodeRimMobile/MobileAppModel.swift', 'iOS/CodeRimLiveActivity/CodeRimLiveViews.swift',
                     'iOS/CodeRimMobileTests/MobileContractTests.swift', 'iOS/generate_project.py',
                     'iOS/Config/CodeRimMobile-Info.plist', 'iOS/CodeRimMobile.xcodeproj/project.pbxproj']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect((False, True, False))

    def test_mac_runtime_changes_select_tests_and_release(self):
        for path in ['rust/platform/macos/src/lib.rs', 'rust/compat/baseline/macos/codex.sql',
                     'Sources/CodeRim/Notch/NotchViewModel.swift', 'Sources/CodeRimUsageCore/TokenUsage.swift',
                     'Sources/CodeRimCLI/main.swift', 'Sources/CodeRimClaudeBridge/main.swift',
                     'Sources/ClaudeBridgeCore/ClaudeRateLimitCodec.swift', 'Sources/CSQLite/module.modulemap',
                     'Sources/CodeRimWidget/CodeRimWidget.swift', 'WidgetExtension/CodeRimWidget.xcodeproj/project.pbxproj',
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
                     'Tests/CodeRimTests/Providers/ProviderMatrixTests.swift',
                     'Tests/CodeRimUsageCoreTests/UsageCoreTests.swift',
                     'Tests/CodeRimCompanionTests/CompanionTests.swift']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect((True, False, False))

    def test_mixed_platform_changes_select_both_and_release(self):
        self.write('Sources/CodeRim/Notch/NotchViewModel.swift')
        self.write('iOS/CodeRimMobile/MobileAppModel.swift')
        self.commit()
        self.expect(True)

    def test_deleted_or_moved_files_keep_the_original_platform_checks(self):
        for path, expected in [('iOS/CodeRimMobile/App.swift', (False, True, False)),
                               ('Sources/CodeRim/App.swift', (True, False, True)),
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
