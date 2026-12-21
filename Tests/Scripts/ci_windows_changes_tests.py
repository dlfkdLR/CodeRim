#!/usr/bin/env python3
"""Verify native Windows selection using real disposable Git histories."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / 'Scripts/ci_windows_changes.sh'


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

    def test_docs_apple_and_relay_changes_need_no_windows_runner(self):
        for path in ['Documentation/plan.md', 'README.md', 'Sources/CodeRim/App.swift',
                     'MobileRelay/src/http.mjs', '.github/workflows/ci.yml',
                     'Rust/cli/src/output.rs', 'Rust/widget/src/rules.rs', 'Rust/windows-cli/README.md']:
            self.write(path)
        self.commit()
        self.expect(False)

    def test_each_windows_or_shared_input_requires_windows(self):
        for path in ['Windows/new.cs', 'Sources/CodeRim/Resources/ProviderScripts/provider.mjs',
                     'Tests/Fixtures/contract.json', '.gitattributes', '.github/workflows/windows.yml',
                     'Scripts/ci_windows_changes.sh', 'Scripts/ci_required_result.sh', 'Scripts/ci_cargo_workspace_is_local.sh',
                     'Scripts/ci_unpack_artifact.py',
                     '.cargo/config', '.cargo/config.toml', 'rust-toolchain', 'rust-toolchain.toml',
                     'Rust/Cargo.toml', 'Rust/Cargo.lock', 'Rust/src/lib.rs', 'Rust/bridge/Cargo.toml',
                     'Rust/bridge/src/windows_history.rs', 'Rust/bridge/build.rs', 'Rust/windows-cli/src/main.rs',
                     'Rust/windows-cli/build.rs', 'Rust/windows-cli/version.rc.in', 'Rust/windows-cli/Cargo.toml',
                     'Rust/windows_calendar.rs', 'Rust/platform_sha256.rs', 'Rust/cli/Cargo.toml', 'Rust/widget/Cargo.toml',
                     'Rust/THIRD-PARTY-NOTICES.txt', 'Rust/windows-cli/THIRD-PARTY-NOTICES.txt',
                     'LICENSE', 'NOTICE', 'Documentation/WINDOWS.md', 'Config/Release.env']:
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

    def test_widget_content_is_apple_only_but_cargo_requires_the_library_path(self):
        path = 'Rust/widget/src/lib.rs'
        self.write(path)
        self.commit()
        self.expect(True)
        self.base = self.git('rev-parse', 'HEAD').strip()
        (self.root / path).write_text('changed widget implementation\n')
        self.commit()
        self.expect(False)
        self.base = self.git('rev-parse', 'HEAD').strip()
        self.git('mv', path, 'Rust/widget/src/renamed.rs')
        self.commit()
        self.expect(True)

    def test_workspace_target_discovery_tracks_structure_and_keeps_content_edits_local(self):
        for path in ['Rust/cli/src/bin/build.rs', 'Rust/widget/src/bin/extra/main.rs',
                     'Rust/cli/examples/example.rs', 'Rust/widget/benches/bench.rs',
                     'Rust/bridge/tests/tool/main.rs', 'Rust/tests/root.rs']:
            with self.subTest(path=path):
                self.base = self.git('rev-parse', 'HEAD').strip()
                self.write(path)
                self.commit()
                self.expect(True)
                self.base = self.git('rev-parse', 'HEAD').strip()
                (self.root / path).write_text('only target contents changed\n')
                self.commit()
                self.expect(False)

    def test_retargeting_a_discovered_bin_symlink_requires_windows(self):
        path = self.root / 'Rust/cli/src/bin'
        path.parent.mkdir(parents=True)
        path.symlink_to('first')
        self.commit()
        self.expect(True)
        self.base = self.git('rev-parse', 'HEAD').strip()
        path.unlink()
        path.symlink_to('second')
        self.commit()
        self.expect(True)

    def test_linked_target_directory_can_change_without_changing_the_link(self):
        link = self.root / 'Rust/cli/src/bin'
        link.parent.mkdir(parents=True)
        link.symlink_to('../../../external')
        self.write('external/valid.rs')
        self.commit()
        self.base = self.git('rev-parse', 'HEAD').strip()
        self.expect(False)
        self.write('external/build.rs')
        self.commit()
        self.expect(True)

    def test_gitlink_edit_is_visible_with_submodule_ignore_all(self):
        path = 'Rust/cli/src/bin'
        (self.root / '.gitmodules').write_text(f'[submodule "bins"]\n\tpath = {path}\n\tignore = all\n')
        self.git('add', '.gitmodules')
        self.git('update-index', '--add', '--cacheinfo', f'160000,{self.base},{path}')
        self.git('commit', '--quiet', '-m', 'register target directory')
        self.base = self.git('rev-parse', 'HEAD').strip()
        self.git('update-index', '--cacheinfo', f'160000,{self.base},{path}')
        self.git('commit', '--quiet', '-m', 'advance target directory')
        self.expect(True)

    def test_whole_tree_diff_error_keeps_windows_checks(self):
        self.write('Documentation/guide.md')
        self.commit()
        commands = self.root / 'commands'
        commands.mkdir()
        fake_git = commands / 'git'
        fake_git.write_text('#!/bin/sh\nfor last do :; done\n'
                            'if [ "$1" = diff ] && [ "$last" = . ]; then exit 128; fi\n'
                            'exec "$CI_FIXTURE_GIT" "$@"\n')
        fake_git.chmod(0o755)
        self.env['CI_FIXTURE_GIT'] = shutil.which('git')
        self.env['PATH'] = str(commands) + os.pathsep + self.env['PATH']
        self.expect(True)

    def test_unknown_or_initial_base_conservatively_requires_windows(self):
        for base in ['', '0' * 40, 'invalid-base']:
            self.expect(True, base=base)


if __name__ == '__main__':
    unittest.main()
