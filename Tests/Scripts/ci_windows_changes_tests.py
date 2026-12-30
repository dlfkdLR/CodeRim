#!/usr/bin/env python3
"""Verify native Windows selection using real disposable Git histories."""
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / 'Scripts/ci_windows_changes.sh'


class WindowsCandidateTests(unittest.TestCase):
    def test_native_rust_checks_run_in_parallel_with_the_legacy_build(self):
        workflow = (SCRIPT.parents[1] / '.github/workflows/windows.yml').read_text(encoding='utf-8')

        def job(name):
            return re.search(rf'^  {name}:\n(.*?)(?=^  [\w-]+:|\Z)', workflow, re.M | re.S)[1]

        for name, arch, runner in [('native-x64', 'x64', 'windows-2025'),
                                   ('windows-arm64-tests', 'arm64', 'windows-11-arm')]:
            with self.subTest(architecture=arch):
                legacy = job(name)
                candidate = job('rust-' + arch)
                self.assertIn('runs-on: ' + runner, legacy)
                self.assertIn('runs-on: ' + runner, candidate)
                self.assertIn('needs: windows-changes\n', candidate)
                self.assertIn('fail-fast: false', candidate)
                self.assertIn("""needs.windows-changes.outputs.packages == 'true' && '["workspace","candidate"]' || '["pr-app","pr-data"]'""", candidate)
                self.assertIn("tags: ['v*']", workflow)
                self.assertIn("github.ref_type == 'tag' && 'release' || github.event_name", workflow)
                self.assertIn('-Phase ${{ matrix.phase }}', candidate)
                self.assertRegex(candidate, r"actions/setup-dotnet@[^\n]+\n        if: matrix.phase == 'candidate'")
                self.assertIn("format('-{0}', matrix.phase)", candidate)
                self.assertIn("inputs.msi_handoff != true && needs.windows-changes.outputs.windows == 'true'", candidate)
                self.assertNotIn('ci-windows.ps1', legacy)
                for step in ('test-installer.ps1', 'test-native.ps1', 'test-msix.ps1'):
                    self.assertIn('Windows/Scripts/' + step, legacy)
                    self.assertNotIn('Windows/Scripts/' + step, candidate)
                self.assertIn(f'ci-windows.ps1 -Architecture {arch} -DisposableHost', candidate)
                self.assertNotIn('continue-on-error', candidate)
                self.assertNotIn('secrets.', candidate)
                self.assertIn('if-no-files-found: error', candidate)
                reports = '${{ runner.temp }}/CodeRim-Rust-' + arch + '/evidence/*.json'
                paths = candidate.split('          path: |', 1)[1].strip().splitlines()
                self.assertEqual([line.strip() for line in paths], [reports, reports + '.sha256'])
        self.assertNotIn('ci-windows.ps1', workflow.split('\n  msi-handoff:\n', 1)[1])


class WindowsChangesTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='coderim-windows-changes-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull)
        self.git('init', '--quiet')
        self.git('config', 'user.name', 'CI fixture')
        self.git('config', 'user.email', 'ci@example.invalid')
        self.write('Windows/original.cs')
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
        result = subprocess.run(['bash', str(SCRIPT), self.base if base is None else base],
                                cwd=self.root, env=self.env, capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, f'windows={str(value).lower()}\n')

    def test_unchanged_tree_needs_no_windows_runner(self):
        self.expect(False)

    def test_fast_checks_use_dotnet_only_when_needed_and_full_runs_package(self):
        def scopes(event):
            output = subprocess.check_output(['bash', str(SCRIPT), self.base, event],
                                             cwd=self.root, env=self.env, text=True)
            return dict(line.split('=') for line in output.splitlines())

        self.write('rust/apps/desktop/src/main.rs')
        self.commit()
        for event in ('pull_request', 'push'):
            self.assertEqual(scopes(event), dict(windows='true', dotnet='false', packages='false'))
        self.write('Windows/src/App.cs')
        self.commit()
        for event in ('pull_request', 'push'):
            self.assertEqual(scopes(event), dict(windows='true', dotnet='true', packages='false'))
        for event in ('workflow_dispatch', 'release'):
            self.assertEqual(scopes(event), dict(windows='true', dotnet='true', packages='true'))

    def test_distribution_runs_check_windows_even_after_an_apple_only_change(self):
        self.write('rust/apple/Phone/Dashboard.swift')
        self.commit()
        for event in ('pull_request', 'push', 'workflow_dispatch', 'release'):
            output = subprocess.check_output(['bash', str(SCRIPT), self.base, event],
                                             cwd=self.root, env=self.env, text=True)
            expected = 'true' if event in ('workflow_dispatch', 'release') else 'false'
            self.assertEqual(dict(line.split('=') for line in output.splitlines()),
                             dict(windows=expected, dotnet=expected, packages=expected))

    def test_docs_apple_and_relay_changes_need_no_windows_runner(self):
        for path in ['Documentation/plan.md', 'README.md', 'Sources/CodeRim/App.swift',
                     'rust/platform/macos/src/lib.rs', 'rust/platform/apple-bridge/src/lib.rs',
                     'rust/apple/Phone/Dashboard.swift', 'rust/apple/Tests/PhoneUITests.swift',
                     'rust/apple/Widgets/WidgetCard.swift', 'rust/apple/ios.py', 'rust/apple/macos.py',
                     'rust/compat/baseline/macos/Reference.swift', 'rust/compat/baseline/macos/verify.py',
                     'rust/compat/baseline/macos/build-reference.sh', 'rust/README.md', 'rust/crates/domain/README.md',
                     'MobileRelay/src/http.mjs', '.github/workflows/ci.yml']:
            self.write(path)
        self.commit()
        self.expect(False)

    def test_each_windows_or_shared_input_requires_windows(self):
        for path in ['Windows/new.cs', 'Sources/CodeRim/Resources/ProviderScripts/provider.mjs',
                     'Sources/CodeRimShared/CompanionProviderID.swift', 'website/providers.js',
                     'rust/crates/mobile/README.md', 'rust/crates/providers/README.md',
                     'Tests/Fixtures/contract.json', '.gitattributes', '.github/workflows/windows.yml',
                     '.github/actions/cargo-cache/action.yml',
                     'LICENSE', 'NOTICE', 'rust/compat/baseline/macos/schema.sql',
                     'rust/compat/baseline/macos/inputs/codex/current.jsonl',
                     'rust/compat/baseline/macos/benchmark.py', 'rust/compat/baseline/macos/release-samples.json',
                     'rust/platform/windows/packaging/ci-windows.ps1', 'Tests/Scripts/ci_windows_changes_tests.py',
                     'rust/Cargo.lock', 'rust/crates/domain/src/lib.rs', 'rust/platform/windows/src/lib.rs',
                     'rust/apps/desktop/src/main.rs', 'Scripts/verify_rust.py', 'Scripts/ci_windows_changes.sh', 'Scripts/ci_required_result.sh']:
            with self.subTest(path=path):
                self.base = self.git('rev-parse', 'HEAD').strip()
                self.write(path)
                self.commit()
                self.expect(True)

    def test_windows_landing_readmes_need_no_windows_runner(self):
        for path in ['Windows/README.md', 'Windows/README.ko.md']:
            with self.subTest(path=path):
                self.write(path)
                self.commit()
                self.expect(False)

    def test_readme_mixed_with_source_still_requires_windows(self):
        self.write('Windows/README.md')
        self.write('Windows/README.ko.md')
        self.write('Windows/src/App.cs')
        self.commit()
        self.expect(True)

    def test_packaged_markdown_still_requires_windows(self):
        self.write('Windows/ThirdParty/NOTICE.md')
        self.commit()
        self.expect(True)

    def test_moving_windows_code_to_an_excluded_tree_still_requires_windows(self):
        (self.root / 'Documentation').mkdir()
        self.git('mv', 'Windows/original.cs', 'Documentation/original.md')
        self.commit()
        self.expect(True)

    def test_deleted_shared_rust_input_requires_windows(self):
        self.write('rust/crates/domain/src/lib.rs')
        self.commit()
        self.base = self.git('rev-parse', 'HEAD').strip()
        self.git('rm', 'rust/crates/domain/src/lib.rs')
        self.commit()
        self.expect(True)

    def test_unknown_or_initial_base_conservatively_requires_windows(self):
        for base in ['', '0' * 40, 'invalid-base']:
            self.expect(True, base=base)


if __name__ == '__main__':
    unittest.main()
